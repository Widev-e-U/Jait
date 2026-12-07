import { stripVTControlCharacters } from "node:util";

const MAX_STREAM_BYTES = 4 * 1024 * 1024;
const MAX_FRAME_CHARACTERS = 512 * 1024;
const MAX_RESPONSE_CHARACTERS = 128 * 1024;
const MAX_JSON_BYTES = 64 * 1024;

type ChatStatus = "tool" | "requires-input";
type ChatResult = { kind: "answer"; content: string; truncated: boolean } | { kind: "cancelled" | "queued" };

interface SendOptions {
  signal: AbortSignal;
  provider?: string;
  model?: string;
  onAdmitted: () => void;
  onStatus: (status: ChatStatus) => void;
}

export function chatGatewayUrl(value: string): URL {
  let url: URL;
  try { url = new URL(value); } catch { throw new Error("Invalid gateway URL"); }
  const loopback = ["localhost", "127.0.0.1", "[::1]"].includes(url.hostname);
  if ((url.protocol !== "https:" && !(loopback && url.protocol === "http:")) ||
    url.username || url.password || url.search || url.hash || url.pathname !== "/") {
    throw new Error("Use an HTTPS gateway origin or a loopback HTTP origin");
  }
  return url;
}

export function validChatSessionId(value: unknown): value is string {
  return typeof value === "string" && /^[A-Za-z0-9_-]{1,256}$/.test(value);
}

export class ChatGateway {
  constructor(private readonly origin: URL, private readonly token: string) {
    if (!/^[!-~]+$/.test(token)) throw new Error("Set JAIT_ACCESS_TOKEN to a Jait access token");
  }

  private async post(path: string, body: object, signal: AbortSignal): Promise<Response> {
    let response: Response;
    try {
      response = await fetch(new URL(path, this.origin), {
        method: "POST",
        headers: { Authorization: `Bearer ${this.token}`, "Content-Type": "application/json" },
        body: JSON.stringify(body),
        redirect: "error",
        signal,
      });
    } catch (error) {
      if (signal.aborted) throw error;
      throw new Error("Could not reach the Jait gateway");
    }
    if (!response.ok) {
      void response.body?.cancel().catch(() => undefined);
      throw new Error(`Jait gateway returned HTTP ${response.status}`);
    }
    return response;
  }

  async createSession(): Promise<string> {
    const response = await this.post("/api/sessions", { name: "Terminal chat" }, AbortSignal.timeout(10_000));
    const session = await readSmallJson(response);
    if (!validChatSessionId(session.id)) throw new Error("Jait did not return a valid session ID");
    return session.id;
  }

  async cancel(sessionId: string): Promise<boolean> {
    const response = await this.post("/api/chat/cancel", { sessionId }, AbortSignal.timeout(5_000));
    return (await readSmallJson(response)).cancelled === true;
  }

  async send(sessionId: string, content: string, options: SendOptions): Promise<ChatResult> {
    const response = await this.post("/api/chat", {
      sessionId, content, mode: "agent", runtimeMode: "supervised", provider: options.provider, model: options.model,
    }, options.signal);
    if (!response.headers.get("content-type")?.toLowerCase().startsWith("text/event-stream")) {
      void response.body?.cancel().catch(() => undefined);
      throw new Error("Jait did not return a chat event stream");
    }
    if (response.status !== 202) options.onAdmitted();
    let answer = "";
    let answerLength = 0;
    let queued = false;
    const statuses = new Set<ChatStatus>();
    const report = (status: ChatStatus) => {
      if (statuses.has(status)) return;
      statuses.add(status);
      options.onStatus(status);
    };
    for await (const event of chatEvents(response)) {
      switch (event.type) {
        case "token":
          if (typeof event.content === "string") {
            answer += event.content.slice(0, Math.max(0, MAX_RESPONSE_CHARACTERS - answerLength));
            answerLength += event.content.length;
          }
          break;
        case "content_rollback":
          if (typeof event.contentLength === "number" && Number.isSafeInteger(event.contentLength)) {
            answerLength = event.contentLength < 0 ? Math.max(0, answerLength + event.contentLength) : Math.min(answerLength, event.contentLength);
            answer = answer.slice(0, answerLength);
          }
          break;
        case "tool_start": report("tool"); break;
        case "approval_required":
        case "user_question": report("requires-input"); break;
        case "queued": queued = true; break;
        case "error": throw new Error("The Jait turn failed. Open the session in Jait for details");
        case "done":
          if (queued) return { kind: "queued" };
          if (event.cancelled === true) return { kind: "cancelled" };
          return { kind: "answer", content: plainTerminalText(answer).replaceAll(this.token, "[redacted]"), truncated: answerLength > MAX_RESPONSE_CHARACTERS };
      }
    }
    throw new Error("The chat stream closed before the turn finished");
  }
}

async function* readChunks(response: Response, maxBytes: number): AsyncGenerator<string> {
  const reader = response.body?.getReader();
  if (!reader) throw new Error("Jait returned an empty response");
  const decoder = new TextDecoder();
  let bytes = 0;
  try {
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      bytes += value.byteLength;
      if (bytes > maxBytes) throw new Error("Jait response exceeds the terminal chat limit");
      yield decoder.decode(value, { stream: true });
    }
    yield decoder.decode();
  } finally {
    void reader.cancel().catch(() => undefined);
    reader.releaseLock();
  }
}

function parseObject(value: string): Record<string, unknown> {
  let object: unknown;
  try { object = JSON.parse(value); } catch { throw new Error("Jait returned invalid JSON"); }
  if (typeof object !== "object" || object === null || Array.isArray(object)) throw new Error("Jait returned invalid JSON");
  return object as Record<string, unknown>;
}

async function readSmallJson(response: Response): Promise<Record<string, unknown>> {
  let body = "";
  for await (const chunk of readChunks(response, MAX_JSON_BYTES)) body += chunk;
  return parseObject(body);
}

async function* chatEvents(response: Response): AsyncGenerator<Record<string, unknown>> {
  let frame = "";
  for await (const chunk of readChunks(response, MAX_STREAM_BYTES)) {
    const frames = (frame + chunk).split(/\r?\n\r?\n/u);
    frame = frames.pop() ?? "";
    if (frame.length > MAX_FRAME_CHARACTERS) throw new Error("Jait event exceeds the terminal chat limit");
    for (const complete of frames) {
      const data = complete.split(/\r?\n/u)
        .filter((line) => line.startsWith("data:"))
        .map((line) => line.slice(5).replace(/^ /u, ""))
        .join("\n");
      if (data) yield parseObject(data);
    }
  }
}

function plainTerminalText(value: string): string {
  return stripVTControlCharacters(value).replace(/[\p{Cc}\p{Bidi_Control}]/gu, (character) =>
    character === "\n" || character === "\t" ? character : "",
  );
}
