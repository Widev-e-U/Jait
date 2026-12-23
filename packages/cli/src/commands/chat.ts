import { createInterface } from "node:readline";
import { Command } from "commander";
import { ChatGateway, chatGatewayUrl, plainTerminalText, validChatSessionId } from "../lib/chat-gateway.js";
import type { ChatProject, ChatSkill } from "../lib/chat-gateway.js";
import { readConfig } from "../lib/storage.js";
import { createDefaultConfig } from "../templates/config.js";

interface ChatOptions {
  gatewayUrl?: string;
  session?: string;
  provider?: string;
  model?: string;
}

interface ChatContext {
  gatewayUrl?: string;
  token?: string;
  project?: ChatProject;
}

const commands = [
  ["/help", "", "Show terminal commands"],
  ["/skills", "", "List enabled Jait skills"],
  ["/skill", " <slug> [prompt]", "Invoke a skill, including one that shares a terminal command name"],
  ["/session", "", "Show the current session ID"],
  ["/new", "", "Start a new chat"],
  ["/resume", " <session-id>", "Switch to an existing chat"],
  ["/provider", " [id|--default]", "Show or change the provider override"],
  ["/model", " [id|--default]", "Show or change the model override"],
  ["/exit", "", "Leave terminal chat"],
  ["/quit", "", "Alias for /exit"],
] as const;

const commandNames: ReadonlySet<string> = new Set(commands.map(([name]) => name));
const commandHelp = commands.map(([name, args, description]) => `  ${(name + args).padEnd(25)}  ${description}`).join("\n");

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
  const gateway = new ChatGateway(chatGatewayUrl(gatewayUrl), token, context.project);
  let sessionId = options.session ?? await gateway.createSession();
  if (options.session !== undefined) await gateway.checkSessionAccess(sessionId);
  let { provider, model } = options;
  let skills: ChatSkill[] = [];
  let pendingSkills: Promise<void> | undefined;
  const refreshSkills = () => {
    pendingSkills ??= gateway.availableSkills().then((available) => { skills = available; })
      .finally(() => { pendingSkills = undefined; });
    return pendingSkills;
  };

  const terminal = process.stdin.isTTY === true && process.stdout.isTTY === true && process.env.TERM !== "dumb";
  const clean = (value: string) => plainTerminalText(value).replaceAll(token, "[redacted]");
  const ui = terminal ? (await import("../lib/chat-tui.js")).createChatTui({
    context: { sessionId, provider, model },
    clean,
    interrupt: () => interrupt(),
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
  }) : undefined;
  const skillsReady = ui ? refreshSkills().catch(() => undefined) : undefined;
  const readlineTerminal = !ui && process.stdin.isTTY === true && process.stderr.isTTY === true;
  const lines = ui ? undefined : createInterface({
    input: process.stdin, output: process.stderr, terminal: readlineTerminal, prompt: "you › ", crlfDelay: Infinity,
  });
  const printStatus = (value: string) => {
    if (ui) ui.status(clean(value));
    else process.stderr.write(`${clean(value)}\n`);
  };
  const prompt = () => {
    ui?.prompt({ sessionId, provider, model });
    if (readlineTerminal) lines?.prompt();
  };
  let turn: { controller: AbortController; admitted: boolean; cancellation?: Promise<void> } | undefined;
  let stopped = false;
  const interrupt = () => {
    const current = turn;
    if (!current) {
      stopped = true;
      ui?.close();
      lines?.close();
      return;
    }
    if (current.cancellation) return;
    current.cancellation = (async () => {
      if (current.admitted) {
        try {
          if (await gateway.cancel(sessionId)) printStatus("Cancellation requested.");
        } catch { printStatus("Could not confirm cancellation. Check the session in Jait."); }
      } else {
        printStatus("Stopped waiting. Check the session in Jait for any accepted turn.");
      }
      current.controller.abort();
    })();
  };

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
          if (command !== "/resume" && command !== "/provider" && command !== "/model" && args.length) {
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
              printStatus(`Session ${sessionId}`);
              break;
            case "/resume":
              if (args.length !== 1 || !validChatSessionId(args[0])) throw new Error("Usage: /resume <session-id>");
              await gateway.checkSessionAccess(args[0]);
              sessionId = args[0];
              printStatus(`Session ${sessionId}`);
              break;
            case "/session":
              printStatus(`Session ${sessionId}`);
              break;
            case "/provider":
            case "/model": {
              if (args.length > 1) throw new Error(`Usage: ${command} [id|--default]`);
              const id = args[0] === "--default" ? undefined : args[0];
              if (command === "/provider") {
                if (args.length && provider !== id) { provider = id; model = undefined; }
                printStatus(`Provider ${provider ?? "(gateway default)"}`);
              } else {
                if (args.length) model = id;
                printStatus(`Model ${model ?? "(gateway default)"}`);
              }
              break;
            }
          }
        } catch (error) {
          printStatus(error instanceof Error ? error.message : "Terminal command failed");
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
          printStatus("Usage: /skill <slug> [prompt]");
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
          signal: AbortSignal.any([current.controller.signal, deadline]),
          onAdmitted: () => { current.admitted = true; },
          onContent: ui?.preview,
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
          if (result.truncated) printStatus("Response truncated. Open the session in Jait for the full answer.");
        } else if (result.kind === "queued") {
          ui?.reportProgramStatus({ state: "idle", message: "Prompt queued in Jait." });
          printStatus("Prompt queued. Follow the session in Jait.");
        } else {
          ui?.reportProgramStatus({ state: "idle" });
          printStatus("Turn cancelled.");
        }
      } catch (error) {
        if (!current.cancellation) {
          const message = deadline.aborted ? "Timed out waiting for the turn. Check the session in Jait."
            : error instanceof Error ? error.message : "Terminal chat failed";
          ui?.reportProgramStatus({ state: "error", message: "Turn failed. Check the session in Jait." });
          printStatus(message);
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
    if (!stopped) ui?.close();
    lines?.close();
    process.off("SIGINT", interrupt);
  }
}
