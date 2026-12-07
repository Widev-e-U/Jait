import { createInterface } from "node:readline";
import { ChatGateway, chatGatewayUrl, validChatSessionId } from "../lib/chat-gateway.js";
import { readConfig } from "../lib/storage.js";
import { createDefaultConfig } from "../templates/config.js";

interface ChatOptions {
  gatewayUrl?: string;
  session?: string;
  provider?: string;
  model?: string;
}

export async function runChat(options: ChatOptions): Promise<void> {
  if (options.session !== undefined && !validChatSessionId(options.session)) throw new Error("Invalid Jait session ID");
  const token = process.env.JAIT_ACCESS_TOKEN;
  if (!token) throw new Error("Set JAIT_ACCESS_TOKEN to a Jait access token");
  const gatewayUrl = options.gatewayUrl ?? `http://127.0.0.1:${(await readConfig() ?? createDefaultConfig()).gatewayPort}`;
  const gateway = new ChatGateway(chatGatewayUrl(gatewayUrl), token);
  const sessionId = options.session ?? await gateway.createSession();
  const terminal = process.stdin.isTTY === true && process.stderr.isTTY === true;
  const lines = createInterface({ input: process.stdin, output: process.stderr, prompt: "You > ", terminal });
  const printStatus = (value: string) => process.stderr.write(`${value.replaceAll(token, "[redacted]")}\n`);
  const prompt = () => { if (terminal) lines.prompt(); };
  let turn: { controller: AbortController; admitted: boolean; cancellation?: Promise<void> } | undefined;
  const interrupt = () => {
    const current = turn;
    if (!current) { lines.close(); return; }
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

  printStatus(`Session ${sessionId}`);
  process.on("SIGINT", interrupt);
  lines.on("SIGINT", interrupt);
  prompt();
  try {
    for await (const line of lines) {
      const content = line.trim();
      if (content === "/exit") break;
      if (!content) { prompt(); continue; }
      const current = { controller: new AbortController(), admitted: false, cancellation: undefined as Promise<void> | undefined };
      turn = current;
      const deadline = AbortSignal.timeout(10 * 60_000);
      try {
        const result = await gateway.send(sessionId, content, {
          provider: options.provider,
          model: options.model,
          signal: AbortSignal.any([current.controller.signal, deadline]),
          onAdmitted: () => { current.admitted = true; },
          onStatus: (status) => printStatus(status === "tool" ? "Working with tools…" : "Open this session in Jait to provide input."),
        });
        if (result.kind === "answer") {
          if (result.content) process.stdout.write(`${result.content}\n`);
          if (result.truncated) printStatus("Response truncated. Open the session in Jait for the full answer.");
        } else if (result.kind === "queued") {
          printStatus("Prompt queued. Follow the session in Jait.");
        } else {
          printStatus("Turn cancelled.");
        }
      } catch (error) {
        if (!current.cancellation) {
          const message = deadline.aborted ? "Timed out waiting for the turn. Check the session in Jait."
            : error instanceof Error ? error.message : "Terminal chat failed";
          printStatus(message);
          if (!terminal) process.exitCode = 1;
        }
      } finally {
        await current.cancellation;
        turn = undefined;
      }
      prompt();
    }
  } finally {
    lines.close();
    process.off("SIGINT", interrupt);
  }
}
