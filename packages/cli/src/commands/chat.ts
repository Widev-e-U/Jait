import { createInterface } from "node:readline";
import { Command } from "commander";
import {
  ChatGateway,
  chatGatewayUrl,
  plainTerminalText,
  resolveReasoningEffortOptions,
  validChatSessionId,
  type ChatMode,
  type ChatModelEntry,
  type ChatProject,
  type ChatProviderEntry,
  type ChatReasoningEffortOption,
  type ChatRuntimeMode,
  type ChatSkill,
} from "../lib/chat-gateway.js";
import type { ChatTuiHandle } from "../lib/chat-tui.js";
import {
  ModeSelectorComponent,
  ProviderModelFlowComponent,
  SessionSelectorComponent,
  type ProviderSelectionResult,
} from "../lib/provider-selector.js";
import { selectorHeight } from "../lib/selector-panel.js";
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
  if (options.session !== undefined) await gateway.checkSessionAccess(sessionId);

  // Explicit CLI flags override remembered terminal selections; otherwise inherit remembered selection.
  let provider = options.provider ?? context.savedSelection?.provider;
  let model = options.model ?? (options.provider ? undefined : context.savedSelection?.model);
  let reasoningEffort = options.effort ?? (options.provider || options.model ? undefined : context.savedSelection?.reasoningEffort);
  let mode: ChatMode = options.mode && VALID_MODES.has(options.mode) ? options.mode : "agent";
  let runtimeMode: ChatRuntimeMode = "supervised";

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

  const persistSelection = async () => {
    await Promise.allSettled([
      context.onSaveSelection?.({ provider, model, reasoningEffort }),
      gateway.updateSessionSelection(sessionId, {
        provider: provider ?? null,
        model: model ?? null,
        reasoningEffort: reasoningEffort ?? null,
      }),
    ]);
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
        },
        () => done(),
        context.scopedNodeChat,
      );
      return { component: selector, focus: selector };
    });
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
            await gateway.checkSessionAccess(selected.id);
            sessionId = selected.id;
            ui?.clearTranscript();
            printStatus(`Resumed session: ${selected.name} (${selected.id})`, "success");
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
    await persistSelection();
  };

  const exitChat = () => {
    stopped = true;
    ui?.close();
    lines?.close();
  };

  const interrupt = () => {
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
  const lines = ui ? undefined : createInterface({
    input: process.stdin, output: process.stderr, terminal: readlineTerminal, prompt: "you › ", crlfDelay: Infinity,
  });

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
      return { component: selector, focus: selector, onClose: () => selector.close() };
    });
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
      gateway.getUserSettings().catch(() => undefined),
      loadProviders(false).catch(() => undefined),
    ]).then(([settings, providers]) => {
      if (stopped) return;
      if (settings) {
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
  lines?.on("SIGINT", interrupt);
  try {
    if (ui) {
      prompt();
      ui.start();
      ui.reportProgramStatus({ state: "idle" });
    } else {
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
              sessionId = await gateway.createSession();
              ui?.clearTranscript();
              printStatus(`Started new session ${sessionId}`, "success");
              if (provider || model || reasoningEffort) {
                void gateway.updateSessionSelection(sessionId, {
                  provider: provider ?? null,
                  model: model ?? null,
                  reasoningEffort: reasoningEffort ?? null,
                }).catch(() => undefined);
              }
              break;
            case "/resume":
              if (args.length === 0 && ui) {
                openSessionSelector();
                continue;
              }
              if (args.length !== 1 || !validChatSessionId(args[0])) throw new Error("Usage: /resume [session-id]");
              await gateway.checkSessionAccess(args[0]);
              sessionId = args[0];
              ui?.clearTranscript();
              printStatus(`Session ${sessionId}`, "success");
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
              const id = args[0] === "--default" ? undefined : args[0];
              if (args.length && provider !== id) {
                provider = id;
                providerLabel = id;
                model = undefined;
                modelLabel = undefined;
                reasoningEffort = undefined;
                activeModelEfforts = undefined;
                if (ui) void persistSelection();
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
                if (ui) void persistSelection();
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
                if (ui) void persistSelection();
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
              } else if (VALID_RUNTIMES.has(arg as ChatRuntimeMode)) {
                runtimeMode = arg as ChatRuntimeMode;
              } else {
                throw new Error("Usage: /mode [agent|ask|plan|swarm|supervised|full-access]");
              }
              printStatus(`Mode: ${mode} · ${runtimeMode}`, "success");
              break;
            }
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
      try {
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
            resolvedProvider = info.provider;
            if (info.model) resolvedModel = info.model;
            ui?.updateContext(currentContext());
          },
          onThinking: ui ? (text) => ui!.updateThinking(text) : undefined,
          onTool: ui ? (event) => ui!.recordTool(event) : undefined,
          onContextUsage: ui ? (usage) => ui!.updateContext({ contextUsage: usage }) : undefined,
          onNotice: ui ? (notice) => ui!.updateActivity(notice) : undefined,
          onStatus: (status) => {
            const kind = status === "permission" || status === "question" ? status : undefined;
            const label = kind ? "Open this session in Jait to provide input."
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
        await current.cancellation;
        if (current.cancellation) ui?.reportProgramStatus({ state: "idle" });
        turn = undefined;
        ui?.finish();
      }
      prompt();
    }
  } finally {
    unsubscribeNode?.();
    if (!stopped) ui?.close();
    lines?.close();
    process.off("SIGINT", interrupt);
  }
}
