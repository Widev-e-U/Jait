import { createInterface } from "node:readline";
import { Command } from "commander";
import {
  ChatGateway,
  chatGatewayUrl,
  plainTerminalText,
  resolveReasoningEffortOptions,
  validChatSessionId,
  type ChatApprovalRequest,
  type ChatMode,
  type PairedChatSelection,
  type ChatModelEntry,
  type ChatProject,
  type ChatProviderEntry,
  type ChatQuestionRequest,
  type ChatReasoningEffortOption,
  type ChatRuntimeMode,
  type ChatSkill,
} from "../lib/chat-gateway.js";
import { ChatSelectionSync } from "../lib/chat-selection-sync.js";
import type { ChatTuiHandle } from "../lib/chat-tui.js";
import { ApprovalPromptComponent, QuestionPromptComponent } from "../lib/interaction-selector.js";
import {
  ModeSelectorComponent,
  ProviderModelFlowComponent,
  SessionSelectorComponent,
  type ProviderSelectionResult,
} from "../lib/provider-selector.js";
import { selectorHeight } from "../lib/selector-panel.js";
import { startGuide } from "../lib/ui-guide.js";
import { SettingsSelectorComponent } from "../lib/settings-selector.js";
import { escapeFolderPath, formatCwd } from "../lib/terminal-path.js";
import { readConfig } from "../lib/storage.js";
import { createDefaultConfig } from "../templates/config.js";

export { canUseTerminalTui, createTerminalPrompts, type TerminalPromptUi } from "../lib/setup-tui.js";

export interface SavedChatSelection {
  provider?: string;
  model?: string;
  reasoningEffort?: string;
}

export interface ChatNodeStatusSource {
  readonly mode: "background" | "session";
  setMode: (next: "background" | "session") => Promise<void>;
  state: "connecting" | "connected" | "disconnected" | "error";
  subscribe: (listener: (event: { state: "connecting" | "connected" | "disconnected" | "error"; message: string }) => void) => () => void;
}

export interface ChatTrustControl {
  isRemembered: () => boolean;
  setRemembered: (remember: boolean) => Promise<void>;
}

interface ChatOptions {
  gatewayUrl?: string;
  session?: string;
  provider?: string;
  model?: string;
  effort?: string;
  mode?: ChatMode;
}

export interface ChatContext {
  gatewayUrl?: string;
  token?: string;
  scopedNodeChat?: boolean;
  nodeCredential?: string;
  project?: ChatProject;
  role?: "gateway" | "node";
  version?: string;
  nodeStatus?: ChatNodeStatusSource;
  savedSelection?: SavedChatSelection;
  onSaveSelection?: (selection: SavedChatSelection) => Promise<void>;
  onLogout?: () => Promise<void>;
  trustControl?: ChatTrustControl;
}

const VALID_MODES = new Set<ChatMode>(["agent", "ask", "plan", "swarm"]);
const VALID_RUNTIMES = new Set<ChatRuntimeMode>(["supervised", "full-access"]);

const commands = [
  ["/providers", " [filter]", "Interactive provider → model → mode picker (Ctrl+P)"],
  ["/model", " [id|--default]", "Pick or set the model for the active provider"],
  ["/provider", " [id|--default]", "Pick or set the provider override"],
  ["/mode", " [agent|ask|plan|swarm|supervised|full-access]", "Switch chat or runtime permission mode"],
  ["/effort", " [level|--default]", "Set reasoning/thinking effort (Shift+Tab to cycle)"],
  ["/new", "", "Start a new chat"],
  ["/resume", " [session-id]", "Switch to an existing chat"],
  ["/session", "", "Show the current session ID"],
  ["/skills", "", "List enabled Jait skills"],
  ["/skill", " <slug> [prompt]", "Invoke a skill, including one that shares a terminal command name"],
  ["/guide", "", "Pair local MCP guidance for this chat"],
  ["/settings", " [node [background|session]]", "Open chat, node and folder settings"],
  ["/trust", "", "Toggle remembered trust for this folder"],
  ["/logout", "", "Clear saved sign-in session and exit"],
  ["/help", "", "Show terminal commands"],
  ["/exit", "", "Leave terminal chat"],
  ["/quit", "", "Alias for /exit"],
] as const;

const commandNames: ReadonlySet<string> = new Set(commands.map(([name]) => name));
const commandHelp = commands.map(([name, args, description]) => `  ${(name + args).padEnd(32)}  ${description}`).join("\n");

export function createChatCommand(
  program = new Command("jait"),
  start: (options: ChatOptions) => Promise<void> = runChat,
): Command {
  return program
    .allowExcessArguments(false)
    .option("--session <id>", "Continue an existing Jait session")
    .option("--gateway-url <url>", "Override the configured gateway URL")
    .option("--provider <id>", "Use a configured provider")
    .option("--model <id>", "Use a configured model")
    .action((options: ChatOptions) => start(options));
}

export async function runChat(options: ChatOptions, context: ChatContext = {}): Promise<void> {
  const token = context.token ?? process.env.JAIT_ACCESS_TOKEN;
  if (!token) throw new Error("Set JAIT_ACCESS_TOKEN to a Jait access token");
  const gatewayUrl = context.gatewayUrl ?? options.gatewayUrl ?? `http://127.0.0.1:${process.env.PORT ?? (await readConfig() ?? createDefaultConfig()).gatewayPort}`;
  const gateway = new ChatGateway(
    chatGatewayUrl(gatewayUrl), token, context.project, context.scopedNodeChat, context.nodeCredential,
  );
  let sessionId = options.session ?? await gateway.createSession();
  const resumed = options.session !== undefined;
  const initial = resumed || context.scopedNodeChat ? await gateway.checkSessionAccess(sessionId) : undefined;
  const flags = options.provider !== undefined || options.model !== undefined || options.effort !== undefined || options.mode !== undefined;
  // A remembered selection seeds new chats only. Explicit flags still win.
  const stored = resumed && initial ? initial.selection : context.savedSelection;
  let provider = options.provider ?? stored?.provider;
  let model = options.model ?? (options.provider ? undefined : stored?.model ?? undefined);
  let reasoningEffort = options.effort ?? (options.provider || options.model ? undefined : stored?.reasoningEffort ?? undefined);
  let mode: ChatMode = options.mode && VALID_MODES.has(options.mode) ? options.mode : initial?.selection.mode ?? "agent";
  let runtimeMode: ChatRuntimeMode = "supervised";
  let liveSelection = Boolean(initial);
  if (context.scopedNodeChat) {
    if (mode === "swarm" || (options.provider && !["auto", "jait"].includes(options.provider))) {
      throw new Error("Paired chats support Jait or Auto with Agent, Ask or Plan in Supervised mode.");
    }
    if (provider && provider !== "auto" && provider !== "jait") {
      provider = model = reasoningEffort = undefined;
    }
    if (!resumed && initial && !provider && !model && !reasoningEffort) {
      const defaults = await gateway.getUserSettings().catch(() => undefined);
      provider = defaults?.chatProvider === "auto" ? "auto" : "jait";
      if (provider === "jait") {
        model = defaults?.selectedModel ?? undefined;
        reasoningEffort = defaults?.reasoningEffort ?? undefined;
      }
    }
    if (initial) provider ??= "jait";
  }

  let resolvedProvider: string | undefined;
  let resolvedModel: string | undefined;
  let resolvedEffort: string | undefined;
  let providerLabel: string | undefined;
  let modelLabel = model ? gateway.modelDisplayName(model) : undefined;
  let activeModelEfforts: ChatReasoningEffortOption[] | undefined;

  let cachedProviders: ChatProviderEntry[] | undefined;
  const cachedModels = new Map<string, ChatModelEntry[]>();

  let skills: ChatSkill[] = [];
  let pendingSkills: Promise<void> | undefined;
  const refreshSkills = () => {
    pendingSkills ??= gateway.availableSkills().then((available) => {
      skills = available;
      ui?.updateContext({ skillCount: skills.length });
    }).finally(() => { pendingSkills = undefined; });
    return pendingSkills;
  };

  const loadProviders = async (refresh = false): Promise<ChatProviderEntry[]> => {
    if (!refresh && cachedProviders) return cachedProviders;
    const list = await gateway.listProviders({ fresh: refresh });
    cachedProviders = list;
    return list;
  };

  const loadModels = async (providerId: string, refresh = false, signal?: AbortSignal): Promise<ChatModelEntry[]> => {
    if (!refresh && cachedModels.has(providerId)) return cachedModels.get(providerId)!;
    const list = await gateway.listModels(providerId, { refresh, signal });
    cachedModels.set(providerId, list);
    return list;
  };

  const terminal = process.stdin.isTTY === true && process.stdout.isTTY === true && process.env.TERM !== "dumb";
  const clean = (value: string) => {
    const text = plainTerminalText(value).replaceAll(token, "[redacted]");
    return context.nodeCredential ? text.replaceAll(context.nodeCredential, "[redacted]") : text;
  };

  let ui: ChatTuiHandle | undefined;
  let stopped = false;
  let turn: { controller: AbortController; admitted: boolean; cancellation?: Promise<void> } | undefined;

  const currentContext = () => ({
    sessionId,
    provider,
    providerLabel,
    model,
    modelLabel: modelLabel ?? (resolvedModel ? gateway.modelDisplayName(resolvedModel) : undefined),
    reasoningEffort,
    resolvedProvider,
    resolvedModel,
    resolvedEffort,
    mode,
    runtimeMode,
    gatewayUrl,
    role: context.role,
    nodeState: context.nodeStatus?.state,
    nodeMode: context.nodeStatus?.mode,
    version: context.version,
    skillCount: skills.length,
  });

  let selectionVersion = 0;
  let switchVersion = 0;
  const resetResolved = () => {
    selectionVersion++;
    resolvedProvider = resolvedModel = resolvedEffort = undefined;
  };

  const applySelection = (choice: PairedChatSelection) => {
    resetResolved();
    provider = choice.provider;
    providerLabel = cachedProviders?.find((entry) => entry.id === provider)?.name;
    model = choice.model ?? undefined;
    modelLabel = model ? gateway.modelDisplayName(model) : undefined;
    reasoningEffort = choice.reasoningEffort ?? undefined;
    activeModelEfforts = undefined;
    mode = choice.mode;
    // Do not call prompt() here: an incoming change can arrive while the
    // editor has a draft, a selector is open or a turn is still running.
    ui?.updateContext(currentContext());
  };
  const sync = new ChatSelectionSync(gateway, (choice) => {
    if (choice.provider !== provider || choice.model !== (model ?? null)
      || choice.reasoningEffort !== (reasoningEffort ?? null) || choice.mode !== mode) {
      applySelection(choice);
    }
  }, (message) => printStatus(message, "warning"));

  const persistSelection = async (change: "initial" | "selection" | "mode" | "effort" = "selection") => {
    resetResolved();
    // Send only the edited settings. The gateway merges these with any edits
    // made in the web composer before this request arrives.
    const patch = liveSelection && change === "mode" ? { mode }
      : liveSelection && change === "effort" ? { reasoningEffort: reasoningEffort ?? null }
      : {
          provider: provider ?? null,
          model: model ?? null,
          reasoningEffort: reasoningEffort ?? null,
          ...(liveSelection && change === "initial" ? { mode } : {}),
        };
    const update = sync.save(sessionId, patch);
    if (change === "selection" || change === "effort") {
      await context.onSaveSelection?.({ provider, model, reasoningEffort }).catch(() =>
        printStatus("Could not remember the selection on this device.", "warning"));
    }
    await update;
  };

  const activateSession = async (id: string, created = false) => {
    const request = ++switchVersion;
    await sync.settled();
    const snapshot = created && !context.scopedNodeChat ? undefined : await gateway.checkSessionAccess(id);
    if (stopped || request !== switchVersion) return false;
    sync.stop();
    sessionId = id;
    liveSelection = Boolean(snapshot);
    ui?.clearTranscript();
    ui?.reportResume(sessionId);
    if (created) {
      if (snapshot || provider || model || reasoningEffort) await persistSelection("initial");
    } else if (snapshot) {
      applySelection(snapshot.selection);
      sync.follow(id, snapshot);
    }
    return true;
  };

  const applySelectionResult = async (result: ProviderSelectionResult) => {
    provider = result.provider;
    providerLabel = result.providerName ?? result.provider;
    model = result.model;
    modelLabel = model ? gateway.modelDisplayName(model, result.modelName) : undefined;
    reasoningEffort = result.reasoningEffort;
    activeModelEfforts = result.availableEfforts;

    const parts = [providerLabel ?? provider, modelLabel].filter(Boolean);
    const summary = parts.length
      ? `${parts.join(" / ")}${reasoningEffort ? ` · ${reasoningEffort}` : ""}`
      : "gateway default";
    printStatus(`Active selection: ${summary}`, "success");
    ui?.prompt(currentContext());
    await persistSelection();
  };

  const openProviderFlow = (initialStep: "provider" | "model" | "effort", initialQuery?: string) => {
    if (!ui) return;
    const activeProviderForModel = provider ?? resolvedProvider;
    const effectiveStep = initialStep === "provider"
      ? "provider"
      : activeProviderForModel
        ? initialStep
        : "provider";
    ui.showSelector((done) => {
      const selector = new ProviderModelFlowComponent({
        tui: ui!.tui,
        initialStep: effectiveStep,
        currentProvider: provider ?? resolvedProvider,
        currentModel: model ?? resolvedModel,
        currentReasoningEffort: reasoningEffort ?? resolvedEffort,
        initialQuery,
        loadProviders,
        loadModels,
        onSelect: (selection) => {
          done();
          void applySelectionResult(selection);
        },
        onCancel: () => {
          done();
        },
      });
      return { component: selector, focus: selector, onClose: () => selector.close() };
    });
  };

  const openModeSelector = () => {
    if (!ui) return;
    ui.showSelector((done) => {
      const selector = new ModeSelectorComponent(
        ui!.tui,
        mode,
        runtimeMode,
        (next) => {
          mode = next.mode;
          runtimeMode = next.runtimeMode;
          done();
          printStatus(`Mode: ${mode} · ${runtimeMode}`, "success");
          ui?.prompt(currentContext());
          if (liveSelection) void persistSelection("mode");
        },
        () => done(),
        context.scopedNodeChat,
      );
      return { component: selector, focus: selector };
    });
  };

  const hydrateSessionHistory = async (targetSessionId: string) => {
    if (!ui) return;
    try {
      const history = await gateway.getSessionMessages(targetSessionId, 40);
      if (stopped || sessionId !== targetSessionId) return;
      if (history.length > 0) {
        ui.appendHistory(history);
      }
    } catch {
      /* best-effort history replay for older gateways or empty sessions */
    }
  };

  const openSessionSelector = () => {
    if (!ui) return;
    ui.showSelector((done) => {
      const selector = new SessionSelectorComponent(
        ui!.tui,
        sessionId,
        () => gateway.listSessions(25),
        async (selected) => {
          done();
          try {
            if (!await activateSession(selected.id)) return;
            printStatus(`Resumed session: ${selected.name} (${selected.id})`, "success");
            await hydrateSessionHistory(sessionId);
            ui?.prompt(currentContext());
          } catch (error) {
            printStatus(error instanceof Error ? error.message : "Could not resume session", "error");
          }
        },
        () => done(),
      );
      return { component: selector, focus: selector, onClose: () => selector.close() };
    });
  };

  const cycleEffort = async () => {
    const activeProv = provider ?? resolvedProvider;
    const activeMod = model ?? resolvedModel;
    if (!activeModelEfforts && activeProv && activeMod) {
      try {
        const models = await loadModels(activeProv);
        if (activeProv !== (provider ?? resolvedProvider) || activeMod !== (model ?? resolvedModel)) return;
        const found = models.find((m) => m.id === activeMod);
        activeModelEfforts = resolveReasoningEffortOptions(found) ?? undefined;
      } catch {
        /* best effort */
      }
    }
    if (!activeModelEfforts?.length) {
      printStatus("Current model does not expose reasoning effort levels. Use /providers (Ctrl+P) to switch.", "muted");
      return;
    }
    const levels: (string | undefined)[] = [undefined, ...activeModelEfforts.map((e) => e.reasoningEffort)];
    const currentIdx = levels.indexOf(reasoningEffort);
    reasoningEffort = levels[(currentIdx + 1) % levels.length];
    printStatus(`Reasoning mode: ${reasoningEffort ?? "default"}`, "success");
    ui?.prompt(currentContext());
    await persistSelection("effort");
  };

  const exitChat = () => {
    stopped = true;
    sync.stop();
    ui?.clearResume();
    ui?.close();
    lines?.close();
  };

  let stopGuide: (() => void) | undefined;
  const interrupt = () => {
    stopGuide?.();
    const current = turn;
    if (!current) {
      exitChat();
      return;
    }
    if (current.cancellation) return;
    current.cancellation = (async () => {
      if (current.admitted) {
        try {
          if (await gateway.cancel(sessionId)) printStatus("Cancellation requested.", "warning");
        } catch { printStatus("Could not confirm cancellation. Check the session in Jait.", "warning"); }
      } else {
        printStatus("Stopped waiting. Check the session in Jait for any accepted turn.", "warning");
      }
      current.controller.abort();
    })();
  };

  if (terminal) {
    const { createChatTui } = await import("../lib/chat-tui.js");
    ui = createChatTui({
      context: currentContext(),
      clean,
      interrupt,
      onExit: exitChat,
      onOpenProviders: () => openProviderFlow("provider"),
      onCycleEffort: () => void cycleEffort(),
      completions: async (prefix) => {
        await skillsReady;
        const candidates = new Map<string, string>();
        if (prefix.toLowerCase().startsWith("/skill ")) {
          for (const { command, description } of skills) candidates.set(`/skill ${command.slice(1)}`, description);
        } else {
          for (const [command, , description] of commands) candidates.set(command, description);
          for (const { command, description } of skills) {
            if (!candidates.has(command)) candidates.set(command, description);
          }
        }
        return [...candidates].filter(([command]) => command.startsWith(prefix.toLowerCase()))
          .map(([command, description]) => ({ value: command, label: command, description }));
      },
    });
  }

  const skillsReady = ui ? refreshSkills().catch(() => undefined) : undefined;
  const readlineTerminal = !ui && process.stdin.isTTY === true && process.stderr.isTTY === true;
  let lines: ReturnType<typeof createInterface> | undefined;

  const printStatus = (value: string, kind: "muted" | "success" | "warning" | "error" = "muted") => {
    if (ui) ui.status(clean(value), kind);
    else process.stderr.write(`${clean(value)}\n`);
  };

  const prompt = () => {
    ui?.prompt(currentContext());
    if (readlineTerminal) lines?.prompt();
  };

  const nodeSettings = async (next?: ChatNodeStatusSource["mode"]) => {
    const node = context.nodeStatus;
    if (!node) {
      printStatus("Node settings are available after you choose Node in jait setup.");
      return;
    }
    try {
      if (next) await node.setMode(next);
    } finally {
      // A failed handover can restore a foreground connection. Reflect the live controller.
      if (!stopped) ui?.updateContext({ nodeMode: node.mode, nodeState: node.state });
    }
    if (stopped) return;
    const background = node.mode === "background";
    const summary = background
      ? "The node stays online after chat closes."
      : "The node disconnects when chat closes.";
    const hint = background
      ? "Use /settings node session to disconnect on exit."
      : "Use /settings node background to keep it online.";
    printStatus(ui ? summary : `${summary} ${hint}`, next ? "success" : "muted");
    if (background && context.trustControl && !context.trustControl.isRemembered()) {
      const action = ui ? "Choose Folder access in /settings" : "Use /trust";
      printStatus(`This folder is only shared until you leave. ${action} to remember it.`, "warning");
    }
  };

  const setFolderTrust = async (remember: boolean) => {
    const trust = context.trustControl;
    if (!trust || trust.isRemembered() === remember) return;
    await trust.setRemembered(remember);
    if (!stopped) printStatus(
      remember
        ? "This folder is now remembered as trusted."
        : "Removed remembered trust for this folder. Jait will ask again next time.",
      remember ? "success" : "warning",
    );
  };

  const openSettings = () => {
    let opened: SettingsSelectorComponent | undefined;
    if (!ui) return;
    const trust = context.trustControl;
    ui.showSelector((done) => {
      const selector = new SettingsSelectorComponent({
        current: currentContext,
        clean,
        folder: trust && {
          path: clean(escapeFolderPath(formatCwd(context.project?.projectPath ?? process.cwd()))),
          isRemembered: () => trust.isRemembered(),
        },
        requestRender: () => ui!.tui.requestRender(),
        availableRows: () => selectorHeight(ui!.tui),
        apply: (choice) => choice === "session" || choice === "background"
          ? nodeSettings(choice)
          : setFolderTrust(choice === "remember"),
        open: (picker) => {
          done();
          if (picker === "mode") openModeSelector();
          else openProviderFlow(picker);
        },
        done,
      });
      opened = selector;
      return { component: selector, focus: selector, onClose: () => selector.close() };
    });
    return opened;
  };

  const unsubscribeNode = ui && context.nodeStatus
    ? context.nodeStatus.subscribe((event) => {
        ui?.updateContext({ nodeState: event.state });
        if (event.state === "disconnected") {
          ui?.status("Node connection dropped — reconnecting in the background…", "warning");
        }
      })
    : undefined;

  // Hydrate display defaults from the gateway best-effort (only in TUI mode so piped tests stay minimal).
  if (ui) {
    void Promise.all([
      liveSelection ? undefined : gateway.getUserSettings().catch(() => undefined),
      loadProviders(false).catch(() => undefined),
    ]).then(([settings, providers]) => {
      if (stopped) return;
      if (settings && !liveSelection && selectionVersion === 0) {
        resolvedProvider = settings.chatProvider ?? undefined;
        resolvedModel = settings.selectedModel ?? undefined;
        resolvedEffort = settings.reasoningEffort ?? undefined;
      }
      if (providers) {
        const activeId = provider ?? resolvedProvider;
        const found = providers.find((entry) => entry.id === activeId);
        if (found) providerLabel = found.name;
      }
      ui?.updateContext(currentContext());
    });
  }

  process.on("SIGINT", interrupt);
  try {
    if (initial) {
      if (!resumed || flags) await persistSelection("initial");
      else sync.follow(sessionId, initial);
    }
    if (stopped) return;
    if (ui) {
      prompt();
      ui.start();
      ui.reportResume(sessionId);
      ui.reportProgramStatus({ state: "idle" });
      if (options.session !== undefined) {
        void hydrateSessionHistory(sessionId);
      }
    } else {
      // Attach readline after startup I/O so piped input cannot be lost.
      lines = createInterface({
        input: process.stdin, output: process.stderr, terminal: readlineTerminal, prompt: "you › ", crlfDelay: Infinity,
      });
      lines.on("SIGINT", interrupt);
      printStatus(`Session ${sessionId}`);
      prompt();
    }
    const messages = ui?.input ?? lines!;
    for await (const line of messages as AsyncIterable<string>) {
      if (stopped) break;
      const content = line.trim();
      if (!content) { prompt(); continue; }
      const [command, ...args] = content.split(/\s+/u);
      if (command && commandNames.has(command) && command !== "/skill") {
        stopGuide?.();
        try {
          if (
            command !== "/resume"
            && command !== "/providers"
            && command !== "/provider"
            && command !== "/model"
            && command !== "/mode"
            && command !== "/effort"
            && command !== "/settings"
            && args.length
          ) {
            throw new Error(`Usage: ${command}`);
          }
          if (command === "/exit" || command === "/quit") break;
          switch (command) {
            case "/help":
              printStatus(commandHelp);
              break;
            case "/skills":
              await refreshSkills();
              printStatus(skills.length ? skills.map(({ command, description }) => {
                const invocation = commandNames.has(command) ? `/skill ${command.slice(1)}` : command;
                return `  ${invocation}${description ? `  ${description}` : ""}`;
              }).join("\n") : "No enabled skills.");
              break;
            case "/new":
              if (await activateSession(await gateway.createSession(), true)) {
                printStatus(`Started new session ${sessionId}`, "success");
              }
              break;
            case "/resume":
              if (args.length === 0 && ui) {
                openSessionSelector();
                continue;
              }
              if (args.length !== 1 || !validChatSessionId(args[0])) throw new Error("Usage: /resume [session-id]");
              if (await activateSession(args[0])) {
                printStatus(`Session ${sessionId}`, "success");
                await hydrateSessionHistory(sessionId);
              }
              break;
            case "/session":
              printStatus(`Session ${sessionId}`);
              break;
            case "/providers": {
              if (ui) {
                openProviderFlow("provider", args.join(" ") || undefined);
                continue;
              }
              const list = await loadProviders(true);
              printStatus(list.map((p) => `  ${p.id.padEnd(20)}  ${p.available ? p.name : `${p.name} (unavailable)`}`).join("\n") || "No providers available.");
              break;
            }
            case "/provider": {
              if (args.length === 0 && ui) {
                openProviderFlow("provider");
                continue;
              }
              if (args.length > 1) throw new Error("Usage: /provider [id|--default]");
              const id = args[0] === "--default" ? (liveSelection ? "jait" : undefined) : args[0];
              if (context.scopedNodeChat && id && id !== "jait" && id !== "auto") {
                throw new Error("A paired chat supports Jait and Auto.");
              }
              if (args.length && provider !== id) {
                provider = id;
                providerLabel = id;
                model = undefined;
                modelLabel = undefined;
                reasoningEffort = undefined;
                activeModelEfforts = undefined;
                if (ui || liveSelection) await persistSelection();
              }
              printStatus(`Provider ${provider ?? "(gateway default)"}`);
              break;
            }
            case "/model": {
              if (args.length === 0 && ui) {
                openProviderFlow("model");
                continue;
              }
              if (args.length > 1) throw new Error("Usage: /model [id|--default]");
              const id = args[0] === "--default" ? undefined : args[0];
              if (args.length) {
                model = id;
                modelLabel = id ? gateway.modelDisplayName(id) : undefined;
                reasoningEffort = undefined;
                activeModelEfforts = undefined;
                if (ui || liveSelection) await persistSelection();
              }
              printStatus(`Model ${modelLabel ?? "(gateway default)"}`);
              break;
            }
            case "/effort": {
              if (args.length === 0 && ui) {
                openProviderFlow("effort");
                continue;
              }
              if (args.length > 1) throw new Error("Usage: /effort [level|--default]");
              const value = args[0] === "--default" ? undefined : args[0];
              if (args.length) {
                reasoningEffort = value;
                if (ui || liveSelection) await persistSelection("effort");
              }
              printStatus(`Reasoning effort ${reasoningEffort ?? "(provider default)"}`);
              break;
            }
            case "/mode": {
              if (args.length === 0 && ui) {
                openModeSelector();
                continue;
              }
              if (args.length === 0) {
                printStatus(`Mode: ${mode} · ${runtimeMode}`);
                break;
              }
              if (args.length > 1) throw new Error("Usage: /mode [agent|ask|plan|swarm|supervised|full-access]");
              const arg = args[0]!.toLowerCase();
              if (context.scopedNodeChat && (arg === "swarm" || arg === "full-access")) {
                throw new Error("This paired node supports Agent, Ask, and Plan with supervised tools.");
              }
              if (VALID_MODES.has(arg as ChatMode)) {
                mode = arg as ChatMode;
                if (liveSelection) await persistSelection("mode");
              } else if (VALID_RUNTIMES.has(arg as ChatRuntimeMode)) {
                runtimeMode = arg as ChatRuntimeMode;
              } else {
                throw new Error("Usage: /mode [agent|ask|plan|swarm|supervised|full-access]");
              }
              printStatus(`Mode: ${mode} · ${runtimeMode}`, "success");
              break;
            }
            case "/guide":
              if (!ui) throw Error("Guidance requires interactive terminal chat.");
              stopGuide = startGuide(ui, openSettings);
              break;
            case "/settings": {
              const [setting, next] = args;
              if ((setting && setting !== "node") || args.length > 2 || (next && next !== "background" && next !== "session")) {
                throw new Error("Usage: /settings [node [background|session]]");
              }
              if (ui && !next && (!setting || context.nodeStatus)) {
                openSettings();
                continue;
              }
              await nodeSettings(next === "background" || next === "session" ? next : undefined);
              break;
            }
            case "/trust": {
              if (!context.trustControl) {
                printStatus("Folder trust persistence is only managed in interactive CLI sessions.");
                break;
              }
              await setFolderTrust(!context.trustControl.isRemembered());
              break;
            }
            case "/logout": {
              if (!context.onLogout) {
                printStatus("No saved terminal login to clear (token came from environment).");
                break;
              }
              await context.onLogout();
              printStatus(
                context.scopedNodeChat && !context.nodeCredential
                  ? "Terminal chat closed. You can manage this node's approval in the gateway."
                  : "Cleared saved terminal sign-in. Leaving chat…",
                "warning",
              );
              stopped = true;
              break;
            }
          }
        } catch (error) {
          printStatus(error instanceof Error ? error.message : "Terminal command failed", "error");
          if (!ui && !readlineTerminal) process.exitCode = 1;
        }
        if (!stopped) prompt();
        continue;
      }

      // Ordinary prompts and native /skill-name invocations use the same supervised gateway route.
      let message = content;
      if (command === "/skill") {
        const invocation = content.match(/^\/skill\s+\/?([a-z0-9][a-z0-9-]*)(?=\s|$)/iu);
        if (!invocation) {
          printStatus("Usage: /skill <slug> [prompt]", "error");
          if (!ui && !readlineTerminal) process.exitCode = 1;
          prompt();
          continue;
        }
        message = `/${invocation[1]}${content.slice(invocation[0].length)}`;
      }
      ui?.begin(content);
      ui?.reportProgramStatus({ state: "working", message: "Waiting for the Jait response." });
      const current = { controller: new AbortController(), admitted: false, cancellation: undefined as Promise<void> | undefined };
      turn = current;
      const deadline = AbortSignal.timeout(10 * 60_000);
      let interactionChain = Promise.resolve();
      const seenInteractionIds = new Set<string>();
      let inlinePromptOpen = false;
      const enqueueInlineInteraction = (task: () => Promise<void>) => {
        if (!ui) return;
        interactionChain = interactionChain.then(async () => {
          if (stopped || current.controller.signal.aborted) return;
          await task();
        }).catch(() => undefined);
      };
      const presentApproval = async (inlineRequest?: ChatApprovalRequest) => {
        if (!ui) return;
        let pending: ChatApprovalRequest[] = [];
        try {
          pending = await gateway.listPendingApprovals(sessionId);
        } catch {
          /* fall back to inline SSE metadata */
        }
        const target = (inlineRequest && pending.find((item) => item.id === inlineRequest.id))
          ?? inlineRequest
          ?? pending.find((item) => !seenInteractionIds.has(`approval:${item.id}`));
        if (!target || seenInteractionIds.has(`approval:${target.id}`)) return;
        seenInteractionIds.add(`approval:${target.id}`);
        await new Promise<void>((resolvePrompt) => {
          if (!ui || stopped || current.controller.signal.aborted) { resolvePrompt(); return; }
          inlinePromptOpen = true;
          ui.showSelector((done) => {
            const finishPrompt = () => {
              inlinePromptOpen = false;
              done();
              resolvePrompt();
            };
            const promptComponent = new ApprovalPromptComponent({
              request: target,
              clean,
              requestRender: () => ui!.tui.requestRender(),
              onDecide: async (decision) => {
                await gateway.decideApproval(target.id, decision);
                finishPrompt();
                printStatus(
                  decision === "reject"
                    ? `Rejected ${target.toolName}.`
                    : decision === "approve-forever"
                      ? `Approved ${target.toolName} (always).`
                      : `Approved ${target.toolName}.`,
                  decision === "reject" ? "warning" : "success",
                );
                ui?.updateActivity("Continuing turn…");
              },
            });
            return {
              component: promptComponent,
              focus: promptComponent,
              onClose: () => {
                promptComponent.close();
                inlinePromptOpen = false;
                resolvePrompt();
              },
            };
          });
        });
      };
      const presentQuestion = async (inlineRequest?: ChatQuestionRequest) => {
        if (!ui) return;
        let pending: ChatQuestionRequest[] = [];
        try {
          pending = await gateway.listPendingQuestions(sessionId);
        } catch {
          /* fall back to inline SSE metadata */
        }
        const target = (inlineRequest && pending.find((item) => item.id === inlineRequest.id))
          ?? inlineRequest
          ?? pending.find((item) => !seenInteractionIds.has(`question:${item.id}`));
        if (!target || seenInteractionIds.has(`question:${target.id}`)) return;
        seenInteractionIds.add(`question:${target.id}`);
        await new Promise<void>((resolvePrompt) => {
          if (!ui || stopped || current.controller.signal.aborted) { resolvePrompt(); return; }
          inlinePromptOpen = true;
          ui.showSelector((done) => {
            const finishPrompt = () => {
              inlinePromptOpen = false;
              done();
              resolvePrompt();
            };
            const promptComponent = new QuestionPromptComponent({
              request: target,
              clean,
              requestRender: () => ui!.tui.requestRender(),
              onSubmit: async (answers) => {
                await gateway.submitQuestion(target.id, answers);
                finishPrompt();
                printStatus(`Submitted answer for "${target.title}".`, "success");
                ui?.updateActivity("Continuing turn…");
              },
              onCancel: async () => {
                await gateway.cancelQuestion(target.id);
                finishPrompt();
                printStatus(`Cancelled question "${target.title}".`, "warning");
                ui?.updateActivity("Continuing turn…");
              },
            });
            return {
              component: promptComponent,
              focus: promptComponent,
              onClose: () => {
                promptComponent.close();
                inlinePromptOpen = false;
                resolvePrompt();
              },
            };
          });
        });
      };
      try {
        await sync.settled();
        const sentVersion = selectionVersion;
        const result = await gateway.send(sessionId, message, {
          provider,
          model,
          mode,
          runtimeMode,
          reasoningEffort,
          signal: AbortSignal.any([current.controller.signal, deadline]),
          onAdmitted: () => { current.admitted = true; },
          onContent: ui?.preview,
          onRequest: (info) => {
            if (sentVersion !== selectionVersion) return;
            resolvedProvider = info.provider;
            if (info.model) resolvedModel = info.model;
            ui?.updateContext(currentContext());
          },
          onThinking: ui ? (text) => ui!.updateThinking(text) : undefined,
          onTool: ui ? (event) => ui!.recordTool(event) : undefined,
          onContextUsage: ui ? (usage) => ui!.updateContext({ contextUsage: usage }) : undefined,
          onNotice: ui ? (notice) => ui!.updateActivity(notice) : undefined,
          onApprovalRequired: ui ? (req) => enqueueInlineInteraction(() => presentApproval(req)) : undefined,
          onUserQuestion: ui ? (req) => enqueueInlineInteraction(() => presentQuestion(req)) : undefined,
          onStatus: (status) => {
            const kind = status === "permission" || status === "question" ? status : undefined;
            const label = kind
              ? (ui
                  ? (kind === "permission" ? "Approval required — respond below." : "Question asked — respond below.")
                  : "Open this session in Jait to provide input.")
              : status === "tool" ? "Working with tools…" : "Receiving the Jait response.";
            ui?.reportProgramStatus({ state: kind ? "blocked" : "working", message: label, kind });
            if (ui) ui.updateActivity(label);
            else printStatus(label);
          },
        });
        if (result.kind === "answer") {
          ui?.reportProgramStatus({ state: "done", message: "Response ready." });
          if (ui) ui.preview(result.content);
          else if (result.content) process.stdout.write(`${result.content}\n`);
          if (result.truncated) printStatus("Response truncated. Open the session in Jait for the full answer.", "warning");
        } else if (result.kind === "queued") {
          ui?.reportProgramStatus({ state: "idle", message: "Prompt queued in Jait." });
          printStatus("Prompt queued. Follow the session in Jait.");
        } else {
          ui?.reportProgramStatus({ state: "idle" });
          printStatus("Turn cancelled.", "warning");
        }
      } catch (error) {
        if (!current.cancellation) {
          const errorText = deadline.aborted ? "Timed out waiting for the turn. Check the session in Jait."
            : error instanceof Error ? error.message : "Terminal chat failed";
          ui?.reportProgramStatus({ state: "error", message: "Turn failed. Check the session in Jait." });
          printStatus(errorText, "error");
          if (!ui && !readlineTerminal) process.exitCode = 1;
        }
      } finally {
        if (inlinePromptOpen) ui?.closeSelector();
        await current.cancellation;
        if (current.cancellation) ui?.reportProgramStatus({ state: "idle" });
        turn = undefined;
        ui?.finish();
      }
      prompt();
    }
  } finally {
    sync.stop();
    stopGuide?.();
    unsubscribeNode?.();
    if (!stopped) ui?.close();
    stopped = true;
    lines?.close();
    await sync.settled();
    process.off("SIGINT", interrupt);
  }
}
