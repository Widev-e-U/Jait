import { isIPv4 } from "node:net";
import { stripVTControlCharacters } from "node:util";

const MAX_STREAM_BYTES = 4 * 1024 * 1024;
const MAX_FRAME_CHARACTERS = 512 * 1024;
const MAX_RESPONSE_CHARACTERS = 128 * 1024;
const MAX_JSON_BYTES = 64 * 1024;
const MAX_SKILLS_BYTES = 1024 * 1024;

export interface ChatProject {
  projectPath: string;
  nodeId: string;
}

export interface ChatSkill {
  id: string;
  name: string;
  description: string;
  command: string;
}

type ChatStatus = "tool" | "permission" | "question" | "responding";
type ChatResult = { kind: "answer"; content: string; truncated: boolean } | { kind: "cancelled" | "queued" };

interface SendOptions {
  signal: AbortSignal;
  provider?: string;
  model?: string;
  onAdmitted: () => void;
  onStatus: (status: ChatStatus) => void;
  onContent?: (content: string) => void;
}

export function chatGatewayUrl(value: string): URL {
  let url: URL;
  try { url = new URL(value); } catch { throw new Error("Invalid gateway URL"); }
  const { hostname } = url;
  const loopback = hostname === "localhost" || hostname === "[::1]" ||
    (isIPv4(hostname) && hostname.startsWith("127."));
  if ((url.protocol !== "https:" && !(loopback && url.protocol === "http:")) ||
    url.username || url.password || url.search || url.hash) {
    throw new Error("Use an HTTPS gateway origin or a loopback HTTP origin");
  }
  if (!url.pathname.endsWith("/")) url.pathname += "/";
  return url;
}

export function validChatSessionId(value: unknown): value is string {
  return typeof value === "string" && /^[A-Za-z0-9_-]{1,256}$/.test(value);
}

export class ChatGateway {
  constructor(private readonly base: URL, private readonly token: string, private readonly project?: ChatProject) {
    if (!/^[!-~]+$/.test(token)) throw new Error("Set JAIT_ACCESS_TOKEN to a Jait access token");
  }

  private async request(path: string, signal: AbortSignal, body?: object): Promise<Response> {
    const headers: Record<string, string> = { Authorization: `Bearer ${this.token}` };
    if (body !== undefined) headers["Content-Type"] = "application/json";
    let response: Response;
    try {
      response = await fetch(new URL(path, this.base), {
        method: body === undefined ? "GET" : "POST",
        headers,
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
    const response = await this.request("api/sessions", AbortSignal.timeout(10_000), {
      name: "Terminal chat", ...this.project,
    });
    const session = await readSmallJson(response);
    if (!validChatSessionId(session.id)) throw new Error("Jait did not return a valid session ID");
    await this.checkProjectScope(session);
    return session.id;
  }

  async checkSessionAccess(sessionId: string): Promise<void> {
    if (!validChatSessionId(sessionId)) throw new Error("Invalid Jait session ID");
    const response = await this.request(`api/sessions/${sessionId}`, AbortSignal.timeout(5_000));
    if (this.project) await this.checkProjectScope(await readSmallJson(response));
    else await response.body?.cancel();
  }

  private async checkProjectScope(session: Record<string, unknown>): Promise<void> {
    if (!this.project) return;
    const mismatch = () => new Error("This chat belongs to a different folder or device. Open Jait from that folder or start a new chat.");
    if (!validChatSessionId(session.projectId)) throw mismatch();
    const response = await this.request(`api/projects/${session.projectId}`, AbortSignal.timeout(10_000));
    const project = jsonObject(await readJson(response, 4 * MAX_JSON_BYTES));
    if (project.rootPath !== this.project.projectPath || project.nodeId !== this.project.nodeId) throw mismatch();
  }

  async cancel(sessionId: string): Promise<boolean> {
    const response = await this.request("api/chat/cancel", AbortSignal.timeout(5_000), { sessionId });
    return (await readSmallJson(response)).cancelled === true;
  }

  async availableSkills(): Promise<ChatSkill[]> {
    const response = await this.request("api/skills", AbortSignal.timeout(5_000));
    const skills = await readJson(response, MAX_SKILLS_BYTES);
    if (!Array.isArray(skills)) throw new Error("Jait did not return a skill list");
    const label = (value: string) => plainTerminalText(value).replaceAll(this.token, "[redacted]").replace(/\s+/gu, " ").trim();
    const available: ChatSkill[] = [];
    for (const skill of skills as unknown[]) {
      if (!isJsonObject(skill) || skill.enabled !== true || typeof skill.id !== "string") continue;
      // Match the web composer and the gateway's explicit skill token normalization.
      const slug = skill.id.toLowerCase().trim().replace(/[\s_]+/gu, "-").replace(/[^a-z0-9-]/gu, "");
      if (!/^[a-z0-9][a-z0-9-]*$/u.test(slug) || slug.includes(this.token.toLowerCase())) continue;
      available.push({
        id: label(skill.id),
        name: (typeof skill.name === "string" && label(skill.name)) || slug,
        description: typeof skill.description === "string" ? label(skill.description) : "",
        command: `/${slug}`,
      });
    }
    return available;
  }

  async send(sessionId: string, content: string, options: SendOptions): Promise<ChatResult> {
    const response = await this.request("api/chat", options.signal, {
      sessionId, content, mode: "agent", runtimeMode: "supervised", provider: options.provider, model: options.model,
    });
    if (!response.headers.get("content-type")?.toLowerCase().startsWith("text/event-stream")) {
      void response.body?.cancel().catch(() => undefined);
      throw new Error("Jait did not return a chat event stream");
    }
    if (response.status !== 202) options.onAdmitted();
    let answer = "";
    let answerLength = 0;
    let queued = false;
    let preview = "";
    const renderAnswer = () => plainTerminalText(answer).replaceAll(this.token, "[redacted]");
    const reportContent = () => {
      if (!options.onContent) return;
      const next = withoutPartialToken(renderAnswer(), this.token);
      if (next === preview) return;
      preview = next;
      options.onContent(preview);
    };
    let previousStatus: ChatStatus | undefined;
    const report = (status: ChatStatus) => {
      if (previousStatus === status) return;
      previousStatus = status;
      options.onStatus(status);
    };
    for await (const event of chatEvents(response)) {
      switch (event.type) {
        case "token":
          if (typeof event.content === "string") {
            const appended = event.content.slice(0, MAX_RESPONSE_CHARACTERS - answer.length);
            answer += appended;
            answerLength += event.content.length;
            if (appended) {
              if (previousStatus === "permission" || previousStatus === "question") report("responding");
              reportContent();
            }
          }
          break;
        case "content_rollback":
          if (typeof event.contentLength === "number" && Number.isSafeInteger(event.contentLength)) {
            answerLength = event.contentLength < 0 ? Math.max(0, answerLength + event.contentLength) : Math.min(answerLength, event.contentLength);
            if (answerLength < answer.length) {
              answer = answer.slice(0, answerLength);
              reportContent();
            }
          }
          break;
        case "tool_start": report("tool"); break;
        case "approval_required": report("permission"); break;
        case "user_question": report("question"); break;
        case "queued": queued = true; break;
        case "error": throw new Error("The Jait turn failed. Open the session in Jait for details");
        case "done":
          if (queued) return { kind: "queued" };
          if (event.cancelled === true) return { kind: "cancelled" };
          return { kind: "answer", content: renderAnswer(), truncated: answerLength > MAX_RESPONSE_CHARACTERS };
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

function parseJson(value: string): unknown {
  try { return JSON.parse(value); } catch { throw new Error("Jait returned invalid JSON"); }
}

function isJsonObject(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function jsonObject(value: unknown): Record<string, unknown> {
  if (!isJsonObject(value)) throw new Error("Jait returned invalid JSON");
  return value;
}

async function readJson(response: Response, maxBytes: number): Promise<unknown> {
  let body = "";
  for await (const chunk of readChunks(response, maxBytes)) body += chunk;
  return parseJson(body);
}

async function readSmallJson(response: Response): Promise<Record<string, unknown>> {
  return jsonObject(await readJson(response, MAX_JSON_BYTES));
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
      if (data) yield jsonObject(parseJson(data));
    }
  }
}

function withoutPartialToken(text: string, token: string): string {
  // Keep a possible credential prefix out of live snapshots until more text arrives.
  for (let length = Math.min(text.length, token.length - 1); length > 0; length--) {
    if (text.endsWith(token.slice(0, length))) return text.slice(0, -length);
  }
  return text;
}

export function plainTerminalText(value: string): string {
  return stripVTControlCharacters(value).replace(/[\p{Cc}\p{Bidi_Control}]/gu, (character) =>
    character === "\n" || character === "\t" ? character : "",
  );
}
