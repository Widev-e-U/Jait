import { isIPv4 } from "node:net";
import { stripVTControlCharacters } from "node:util";

const MAX_STREAM_BYTES = 4 * 1024 * 1024;
const MAX_FRAME_CHARACTERS = 512 * 1024;
const MAX_RESPONSE_CHARACTERS = 128 * 1024;
const MAX_THINKING_CHARACTERS = 32 * 1024;
const MAX_JSON_BYTES = 64 * 1024;
const MAX_CATALOG_BYTES = 2 * 1024 * 1024;

export type ChatMode = "agent" | "ask" | "plan" | "swarm";
export type ChatRuntimeMode = "supervised" | "full-access";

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

export interface ChatProviderEntry {
  id: string;
  providerType?: string;
  name: string;
  description: string;
  installed: boolean;
  available: boolean;
  unavailableReason?: string;
  modes: ChatRuntimeMode[];
  nodeId: string;
  nodeName: string;
  recentReplies: number;
}

export interface ChatReasoningEffortOption {
  reasoningEffort: string;
  label: string;
  description: string;
}

export interface ChatModelEntry {
  id: string;
  name: string;
  description?: string;
  isDefault?: boolean;
  group?: string;
  reasoningEffortSupported?: boolean;
  supportedReasoningEfforts?: Array<{
    reasoningEffort: string;
    description?: string;
  }>;
}

export interface ChatUserSettings {
  chatProvider?: string;
  selectedModel?: string | null;
  reasoningEffort?: string | null;
  defaultChatRuntimeMode?: ChatRuntimeMode;
}

export interface PairedChatSelection {
  provider: "jait" | "auto";
  model: string | null;
  reasoningEffort: string | null;
  mode: Exclude<ChatMode, "swarm">;
}

export interface SelectionSnapshot {
  selection: PairedChatSelection;
  revision: string;
}

export interface SelectionPatch {
  provider?: string | null;
  model?: string | null;
  reasoningEffort?: string | null;
  mode?: ChatMode;
}

export interface ChatSessionSummary {
  id: string;
  name: string;
  updatedAt?: string;
  projectId?: string | null;
  projectPath?: string | null;
}

export interface ChatContextUsage {
  total: number;
  limit: number;
  ratio: number;
}

export interface ChatToolEvent {
  callId: string;
  tool: string;
  phase: "start" | "result";
  ok?: boolean;
  message?: string;
}

export interface ChatRequestInfo {
  provider: string;
  model?: string;
  mode?: string;
  runtimeMode?: string;
}

export type ChatApprovalDecision = "approve" | "approve-forever" | "reject";

export interface ChatApprovalRequest {
  id: string;
  toolName: string;
  summary?: string;
  risk?: string;
  previewText?: string;
  canApproveForever?: boolean;
  individualApproval?: boolean;
}

export interface ChatQuestionOption {
  label: string;
  description?: string;
  recommended?: boolean;
}

export interface ChatQuestionItem {
  id: string;
  header?: string;
  question: string;
  options?: ChatQuestionOption[];
  multiSelect?: boolean;
  allowFreeformInput?: boolean;
}

export interface ChatQuestionRequest {
  id: string;
  title: string;
  questions: ChatQuestionItem[];
}

export interface ChatQuestionAnswer {
  selected: string[];
  freeText?: string;
  skipped: boolean;
}

export interface ChatHistoryMessage {
  id?: string;
  role: "user" | "assistant" | "system";
  content: string;
  createdAt?: string;
}

type ChatStatus = "tool" | "permission" | "question" | "responding";
type ChatResult = { kind: "answer"; content: string; truncated: boolean } | { kind: "cancelled" | "queued" };

interface SendOptions {
  signal: AbortSignal;
  provider?: string;
  model?: string;
  mode?: ChatMode;
  runtimeMode?: ChatRuntimeMode;
  reasoningEffort?: string;
  onAdmitted: () => void;
  onStatus: (status: ChatStatus) => void;
  onContent?: (content: string) => void;
  onRequest?: (info: ChatRequestInfo) => void;
  onThinking?: (thinking: string) => void;
  onTool?: (event: ChatToolEvent) => void;
  onContextUsage?: (usage: ChatContextUsage) => void;
  onNotice?: (message: string) => void;
  onApprovalRequired?: (request?: ChatApprovalRequest) => void;
  onUserQuestion?: (request?: ChatQuestionRequest) => void;
}

const DEFAULT_REASONING_EFFORTS: ChatReasoningEffortOption[] = [
  { reasoningEffort: "minimal", label: "Minimal", description: "Fastest, least thinking" },
  { reasoningEffort: "low", label: "Low", description: "Brief reasoning" },
  { reasoningEffort: "medium", label: "Medium", description: "Balanced speed and depth" },
  { reasoningEffort: "high", label: "High", description: "Deepest reasoning" },
];

export function formatReasoningEffortLabel(value: string): string {
  return value
    .split(/[-_]/u)
    .map((part) => (part ? `${part.charAt(0).toUpperCase()}${part.slice(1)}` : part))
    .join(" ");
}

/**
 * Effort/mode options for a model, or null when the model takes no reasoning effort option.
 * Mirrors apps/web/src/lib/reasoning-effort-options.ts.
 */
export function resolveReasoningEffortOptions(model: ChatModelEntry | null | undefined): ChatReasoningEffortOption[] | null {
  if (!model) return null;
  if (model.supportedReasoningEfforts?.length) {
    return model.supportedReasoningEfforts.map((effort) => {
      const label = formatReasoningEffortLabel(effort.reasoningEffort);
      return {
        reasoningEffort: effort.reasoningEffort,
        label,
        description: effort.description ?? `Use ${label.toLowerCase()} reasoning`,
      };
    });
  }
  return model.reasoningEffortSupported ? DEFAULT_REASONING_EFFORTS : null;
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

export function validProviderId(value: unknown): value is string {
  return typeof value === "string" && /^[A-Za-z0-9._:-]{1,128}$/.test(value) && value !== "." && value !== "..";
}

export class ChatGateway {
  constructor(
    private readonly base: URL,
    private readonly token: string,
    private readonly project?: ChatProject,
    private readonly scopedNodeChat = false,
    private readonly nodeCredential?: string,
  ) {
    if (!/^[!-~]+$/.test(token)) throw new Error("Set JAIT_ACCESS_TOKEN to a Jait access token");
    if (nodeCredential !== undefined && (!scopedNodeChat || !/^jait-node-[A-Za-z0-9_-]{43}$/u.test(nodeCredential))) {
      throw new Error("Invalid device credential for terminal chat");
    }
  }

  private renderSafe(value: string, streaming = false): string {
    let text = plainTerminalText(value).replaceAll(this.token, "[redacted]");
    if (this.nodeCredential) text = text.replaceAll(this.nodeCredential, "[redacted]");
    if (!streaming) return text;
    text = withoutPartialToken(text, this.token);
    return this.nodeCredential ? withoutPartialToken(text, this.nodeCredential) : text;
  }

  private sanitizeLabel(value: string): string {
    return this.renderSafe(value).replace(/\s+/gu, " ").trim();
  }

  private async request(
    path: string,
    signal: AbortSignal,
    body?: object,
    method: "GET" | "POST" | "PATCH" = body === undefined ? "GET" : "POST",
  ): Promise<Response> {
    const headers: Record<string, string> = { Authorization: `Bearer ${this.token}` };
    if (this.nodeCredential) headers["X-Jait-Node-Credential"] = this.nodeCredential;
    if (body !== undefined) headers["Content-Type"] = "application/json";
    let response: Response;
    try {
      const route = this.scopedNodeChat ? path.replace(/^api\//u, "api/terminal-chat/") : path;
      const requestInit: RequestInit = {
        method,
        headers,
        redirect: "error",
        signal,
      };
      if (body !== undefined) requestInit.body = JSON.stringify(body);
      response = await fetch(new URL(route, this.base), requestInit);
    } catch (error) {
      if (signal.aborted) throw error;
      throw new Error("Could not reach the Jait gateway");
    }
    if (!response.ok) {
      if (response.status === 503 && path === "api/chat" && response.headers.get("content-type")?.startsWith("application/json")) {
        const error = await readSmallJson(response).catch(() => undefined);
        if (error?.error === "REMOTE_NODE_UNAVAILABLE") {
          throw new Error(this.scopedNodeChat
            ? "The paired device is offline. Reconnect it before sending another message."
            : "This gateway cannot run chat on the remote device. Update the gateway and restart the CLI.");
        }
      }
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

  private readSelection(sessionId: string, data: Record<string, unknown>): SelectionSnapshot | undefined {
    if (!this.scopedNodeChat || (data.selection === undefined && data.revision === undefined)) return;
    const { selection, revision } = data;
    const invalid = () => new Error("Invalid paired chat selection");
    if (data.id !== sessionId || !isJsonObject(selection) || typeof revision !== "string" ||
      !/^[a-f0-9]{64}$/u.test(revision)) throw invalid();
    const { provider, model, reasoningEffort, mode } = selection;
    if ((provider !== "jait" && provider !== "auto") ||
      (mode !== "agent" && mode !== "ask" && mode !== "plan") ||
      (model !== null && (typeof model !== "string" || !model.trim() || model.length > 256 ||
        /[\p{Cc}\p{Bidi_Control}]/u.test(model) || this.renderSafe(model) !== model)) ||
      (reasoningEffort !== null && (typeof reasoningEffort !== "string" ||
        !/^[a-z0-9][a-z0-9._-]{0,63}$/iu.test(reasoningEffort)))) throw invalid();
    return { selection: { provider, model, reasoningEffort, mode }, revision };
  }

  async checkSessionAccess(sessionId: string, signal?: AbortSignal): Promise<SelectionSnapshot | undefined> {
    if (!validChatSessionId(sessionId)) throw new Error("Invalid Jait session ID");
    const timeout = AbortSignal.timeout(5_000);
    const response = await this.request(`api/sessions/${sessionId}`, signal ? AbortSignal.any([signal, timeout]) : timeout);
    if (!this.project && !this.scopedNodeChat) {
      await response.body?.cancel();
      return;
    }
    const session = await readSmallJson(response);
    await this.checkProjectScope(session, signal);
    return this.readSelection(sessionId, session);
  }

  async waitForSelection(sessionId: string, revision: string, signal: AbortSignal): Promise<boolean> {
    if (!this.scopedNodeChat || !validChatSessionId(sessionId) || !/^[a-f0-9]{64}$/u.test(revision)) {
      throw new Error("Invalid paired chat subscription");
    }
    const response = await this.request(`api/sessions/${sessionId}?after=${revision}`,
      AbortSignal.any([signal, AbortSignal.timeout(25_000)]));
    const { changed } = await readSmallJson(response);
    if (typeof changed !== "boolean") throw new Error("Invalid paired chat notification");
    return changed;
  }

  async updateSessionSelection(sessionId: string, selection: SelectionPatch): Promise<SelectionSnapshot | undefined> {
    if (!validChatSessionId(sessionId)) return;
    const response = await this.request(`api/sessions/${sessionId}`, AbortSignal.timeout(5_000), selection, "PATCH");
    if (this.scopedNodeChat && response.status !== 204) {
      return this.readSelection(sessionId, await readSmallJson(response));
    }
    await response.body?.cancel().catch(() => undefined);
    return;
  }

  async listSessions(limit = 20): Promise<ChatSessionSummary[]> {
    const clamped = Math.max(1, Math.min(50, Math.floor(limit)));
    const query = new URLSearchParams({ status: "active", limit: String(clamped) });
    if (this.scopedNodeChat && this.project) query.set("projectPath", this.project.projectPath);
    const response = await this.request(`api/sessions?${query}`, AbortSignal.timeout(8_000));
    const payload = await readJson(response, MAX_CATALOG_BYTES);
    const list = isJsonObject(payload) && Array.isArray(payload.sessions) ? payload.sessions : [];
    const results: ChatSessionSummary[] = [];
    for (const item of list) {
      if (!isJsonObject(item) || !validChatSessionId(item.id)) continue;
      if (this.project) {
        const projectPath = typeof item.projectPath === "string" ? item.projectPath : null;
        if (projectPath && projectPath !== this.project.projectPath) continue;
      }
      results.push({
        id: item.id,
        name: typeof item.name === "string" && item.name.trim() ? this.sanitizeLabel(item.name) : "Untitled chat",
        updatedAt: typeof item.updatedAt === "string" ? item.updatedAt : undefined,
        projectId: typeof item.projectId === "string" ? item.projectId : null,
        projectPath: typeof item.projectPath === "string" ? this.sanitizeLabel(item.projectPath) : null,
      });
    }
    return results;
  }

  async getUserSettings(): Promise<ChatUserSettings> {
    const response = await this.request("api/auth/settings", AbortSignal.timeout(5_000));
    const data = jsonObject(await readJson(response, 4 * MAX_JSON_BYTES));
    const runtime = data.default_chat_runtime_mode === "full-access" || data.default_chat_runtime_mode === "supervised"
      ? data.default_chat_runtime_mode
      : undefined;
    return {
      chatProvider: typeof data.chat_provider === "string" && data.chat_provider.trim()
        ? this.sanitizeLabel(data.chat_provider)
        : undefined,
      selectedModel: typeof data.selected_model === "string" && data.selected_model.trim()
        ? this.sanitizeLabel(data.selected_model)
        : null,
      reasoningEffort: typeof data.reasoning_effort === "string" && data.reasoning_effort.trim()
        ? this.sanitizeLabel(data.reasoning_effort)
        : null,
      defaultChatRuntimeMode: runtime,
    };
  }

  async listProviders(options?: { fresh?: boolean }): Promise<ChatProviderEntry[]> {
    const path = options?.fresh ? "api/providers?fresh=1" : "api/providers";
    const response = await this.request(path, AbortSignal.timeout(12_000));
    const payload = jsonObject(await readJson(response, MAX_CATALOG_BYTES));
    if (!Array.isArray(payload.providers)) throw new Error("Jait did not return a provider list");

    const scopeNodeId = this.project?.nodeId && this.project.nodeId !== "gateway"
      ? this.project.nodeId
      : "gateway";

    const parsed: ChatProviderEntry[] = [];
    for (const raw of payload.providers as unknown[]) {
      if (!isJsonObject(raw) || !validProviderId(raw.id)) continue;
      const nodeId = typeof raw.nodeId === "string" && raw.nodeId.trim() ? raw.nodeId.trim() : "gateway";
      const installed = raw.installed !== false;
      const isGatewayNative = raw.id === "jait" || raw.id === "auto";
      if (!isGatewayNative && !installed) continue;
      if (scopeNodeId === "gateway") {
        if (nodeId !== "gateway") continue;
      } else if (!isGatewayNative && nodeId !== scopeNodeId) {
        continue;
      }

      const rawModes = Array.isArray(raw.modes) ? raw.modes : [];
      const modes = rawModes.filter((m): m is ChatRuntimeMode => m === "supervised" || m === "full-access");
      parsed.push({
        id: raw.id,
        providerType: typeof raw.providerType === "string" ? this.sanitizeLabel(raw.providerType) : undefined,
        name: typeof raw.name === "string" && raw.name.trim() ? this.sanitizeLabel(raw.name) : raw.id,
        description: typeof raw.description === "string" ? this.sanitizeLabel(raw.description) : "",
        installed,
        available: isGatewayNative ? true : raw.available === true,
        unavailableReason: typeof raw.unavailableReason === "string" ? this.sanitizeLabel(raw.unavailableReason) : undefined,
        modes: modes.length > 0 ? modes : ["supervised", "full-access"],
        nodeId,
        nodeName: typeof raw.nodeName === "string" && raw.nodeName.trim()
          ? this.sanitizeLabel(raw.nodeName)
          : (nodeId === "gateway" ? "Gateway" : nodeId),
        recentReplies: typeof raw.recentReplies === "number" && Number.isFinite(raw.recentReplies) ? raw.recentReplies : 0,
      });
    }
    return parsed;
  }

  /** Display only. The full jait://backend/instance/model ID must survive selection. */
  modelDisplayName(id: string, name?: string): string {
    const label = name ? this.sanitizeLabel(name) : "";
    if (label && !label.startsWith("jait://")) return label;
    const value = this.sanitizeLabel(id);
    if (!value.startsWith("jait://")) return value;
    const segment = /^jait:\/\/[^/]+\/[^/]+\/(.+)$/u.exec(value)?.[1];
    if (!segment) return "Unnamed model";
    try {
      // Percent decoding can introduce control characters or a redacted token.
      return this.sanitizeLabel(decodeURIComponent(segment)) || "Unnamed model";
    } catch {
      return segment;
    }
  }

  async listModels(providerId: string, options?: { refresh?: boolean; signal?: AbortSignal }): Promise<ChatModelEntry[]> {
    if (!validProviderId(providerId)) throw new Error("Invalid provider ID");
    const timeout = AbortSignal.timeout(15_000);
    const signal = options?.signal ? AbortSignal.any([options.signal, timeout]) : timeout;
    const query = options?.refresh ? "?refresh=true" : "";
    const response = await this.request(`api/providers/${encodeURIComponent(providerId)}/models${query}`, signal);
    const payload = jsonObject(await readJson(response, MAX_CATALOG_BYTES));
    if (!Array.isArray(payload.models)) return [];

    const models: ChatModelEntry[] = [];
    for (const raw of payload.models as unknown[]) {
      if (!isJsonObject(raw) || typeof raw.id !== "string" || !raw.id.trim()) continue;
      const id = this.sanitizeLabel(raw.id);
      if (!id) continue;
      const supportedReasoningEfforts = Array.isArray(raw.supportedReasoningEfforts)
        ? raw.supportedReasoningEfforts.flatMap((entry) => {
            if (!isJsonObject(entry) || typeof entry.reasoningEffort !== "string" || !entry.reasoningEffort.trim()) return [];
            const effort = this.sanitizeLabel(entry.reasoningEffort);
            if (!effort) return [];
            return [{
              reasoningEffort: effort,
              ...(typeof entry.description === "string" && entry.description.trim()
                ? { description: this.sanitizeLabel(entry.description) }
                : {}),
            }];
          })
        : undefined;
      models.push({
        id,
        name: this.modelDisplayName(id, typeof raw.name === "string" ? raw.name : undefined),
        ...(typeof raw.description === "string" && raw.description.trim()
          ? { description: this.sanitizeLabel(raw.description) }
          : {}),
        ...(raw.isDefault === true ? { isDefault: true } : {}),
        ...(typeof raw.group === "string" && raw.group.trim()
          ? { group: this.sanitizeLabel(raw.group) }
          : {}),
        ...(raw.reasoningEffortSupported === true ? { reasoningEffortSupported: true } : {}),
        ...(supportedReasoningEfforts?.length ? { supportedReasoningEfforts } : {}),
      });
    }
    return models;
  }

  private async checkProjectScope(session: Record<string, unknown>, signal?: AbortSignal): Promise<void> {
    if (!this.project) return;
    const mismatch = () => new Error("This chat belongs to a different folder or device. Open Jait from that folder or start a new chat.");
    if (!validChatSessionId(session.projectId)) throw mismatch();
    const timeout = AbortSignal.timeout(10_000);
    const response = await this.request(`api/projects/${session.projectId}`, signal ? AbortSignal.any([signal, timeout]) : timeout);
    const project = jsonObject(await readJson(response, 4 * MAX_JSON_BYTES));
    if (project.rootPath !== this.project.projectPath || project.nodeId !== this.project.nodeId) throw mismatch();
  }

  async cancel(sessionId: string): Promise<boolean> {
    const response = await this.request("api/chat/cancel", AbortSignal.timeout(5_000), { sessionId });
    return (await readSmallJson(response)).cancelled === true;
  }

  async getSessionMessages(sessionId: string, limit = 50): Promise<ChatHistoryMessage[]> {
    if (!validChatSessionId(sessionId)) throw new Error("Invalid Jait session ID");
    const clamped = Math.max(1, Math.min(100, Math.floor(limit)));
    const response = await this.request(`api/sessions/${sessionId}/messages?limit=${clamped}`, AbortSignal.timeout(8_000));
    const payload = await readJson(response, MAX_CATALOG_BYTES);
    const rawList = isJsonObject(payload) && Array.isArray(payload.messages) ? payload.messages : [];
    const messages: ChatHistoryMessage[] = [];
    for (const item of rawList) {
      if (!isJsonObject(item)) continue;
      const role = item.role === "user" || item.role === "assistant" || item.role === "system" ? item.role : undefined;
      if (!role || typeof item.content !== "string") continue;
      const content = this.renderSafe(item.content).trim();
      if (!content) continue;
      messages.push({
        id: typeof item.id === "string" ? this.sanitizeLabel(item.id) : undefined,
        role,
        content,
        createdAt: typeof item.createdAt === "string" ? item.createdAt : undefined,
      });
    }
    return messages;
  }

  private parseApprovalRequest(raw: Record<string, unknown>): ChatApprovalRequest | undefined {
    const id = typeof raw.id === "string" ? raw.id
      : typeof raw.requestId === "string" ? raw.requestId
      : typeof raw.request_id === "string" ? raw.request_id
      : undefined;
    if (!id || !validChatSessionId(id)) return undefined;
    const toolRaw = typeof raw.toolName === "string" ? raw.toolName
      : typeof raw.tool === "string" ? raw.tool
      : "tool";
    const summary = typeof raw.summary === "string" && raw.summary.trim()
      ? this.sanitizeLabel(raw.summary)
      : typeof raw.reason === "string" && raw.reason.trim()
        ? this.sanitizeLabel(raw.reason)
        : undefined;
    const risk = typeof raw.risk === "string" && raw.risk.trim() ? this.sanitizeLabel(raw.risk) : undefined;
    const previewSource = isJsonObject(raw.preview) ? raw.preview : isJsonObject(raw.args) ? raw.args : undefined;
    let previewText: string | undefined;
    if (previewSource) {
      const entries = Object.entries(previewSource)
        .slice(0, 6)
        .map(([k, v]) => `${this.sanitizeLabel(k)}: ${this.sanitizeLabel(typeof v === "string" ? v : JSON.stringify(v))}`)
        .filter(Boolean);
      if (entries.length > 0) previewText = entries.join(" · ");
    }
    return {
      id,
      toolName: this.sanitizeLabel(toolRaw) || "tool",
      summary,
      risk,
      previewText,
      canApproveForever: raw.canApproveForever === true || raw.can_approve_forever === true,
      individualApproval: raw.individualApproval === true || raw.individual_approval === true,
    };
  }

  private parseQuestionRequest(raw: Record<string, unknown>): ChatQuestionRequest | undefined {
    const id = typeof raw.id === "string" ? raw.id
      : typeof raw.requestId === "string" ? raw.requestId
      : typeof raw.request_id === "string" ? raw.request_id
      : undefined;
    if (!id || !validChatSessionId(id)) return undefined;
    const rawQuestions = Array.isArray(raw.questions) ? raw.questions : [];
    const questions: ChatQuestionItem[] = [];
    for (let i = 0; i < rawQuestions.length; i++) {
      const item = rawQuestions[i];
      if (!isJsonObject(item) || typeof item.question !== "string" || !item.question.trim()) continue;
      const qId = typeof item.id === "string" && item.id.trim() ? this.sanitizeLabel(item.id) : String(i);
      const options: ChatQuestionOption[] | undefined = Array.isArray(item.options)
        ? item.options.flatMap((opt) => {
            if (!isJsonObject(opt) || typeof opt.label !== "string" || !opt.label.trim()) return [];
            return [{
              label: this.sanitizeLabel(opt.label),
              ...(typeof opt.description === "string" && opt.description.trim()
                ? { description: this.sanitizeLabel(opt.description) }
                : {}),
              ...(opt.recommended === true ? { recommended: true } : {}),
            }];
          })
        : undefined;
      questions.push({
        id: qId,
        header: typeof item.header === "string" && item.header.trim() ? this.sanitizeLabel(item.header) : undefined,
        question: this.sanitizeLabel(item.question),
        options: options?.length ? options : undefined,
        multiSelect: item.multiSelect === true,
        allowFreeformInput: item.allowFreeformInput !== false,
      });
    }
    if (questions.length === 0) return undefined;
    const title = typeof raw.title === "string" && raw.title.trim() ? this.sanitizeLabel(raw.title) : "Question from Jait";
    return { id, title, questions };
  }

  async listPendingApprovals(sessionId: string): Promise<ChatApprovalRequest[]> {
    if (!validChatSessionId(sessionId)) throw new Error("Invalid Jait session ID");
    const response = await this.request(`api/consent/pending/${sessionId}`, AbortSignal.timeout(5_000));
    const payload = await readJson(response, MAX_CATALOG_BYTES);
    const list = isJsonObject(payload) && Array.isArray(payload.requests) ? payload.requests : [];
    return list.flatMap((item) => {
      if (!isJsonObject(item)) return [];
      const parsed = this.parseApprovalRequest(item);
      return parsed ? [parsed] : [];
    });
  }

  async decideApproval(requestId: string, decision: ChatApprovalDecision, reason?: string): Promise<void> {
    if (!validChatSessionId(requestId)) throw new Error("Invalid approval request ID");
    const action = decision === "reject" ? "reject" : "approve";
    const body: Record<string, unknown> = decision === "approve-forever"
      ? { scope: "forever" }
      : decision === "approve"
        ? { scope: "once" }
        : { reason: reason ?? "Rejected in terminal chat" };
    const response = await this.request(`api/consent/${requestId}/${action}`, AbortSignal.timeout(8_000), body);
    await response.body?.cancel().catch(() => undefined);
  }

  async listPendingQuestions(sessionId: string): Promise<ChatQuestionRequest[]> {
    if (!validChatSessionId(sessionId)) throw new Error("Invalid Jait session ID");
    const query = new URLSearchParams({ sessionId });
    const response = await this.request(`api/user-questions/requests?${query}`, AbortSignal.timeout(5_000));
    const payload = await readJson(response, MAX_CATALOG_BYTES);
    const list = isJsonObject(payload) && Array.isArray(payload.requests) ? payload.requests : [];
    return list.flatMap((item) => {
      if (!isJsonObject(item)) return [];
      const parsed = this.parseQuestionRequest(item);
      return parsed ? [parsed] : [];
    });
  }

  async submitQuestion(requestId: string, answers: Record<string, ChatQuestionAnswer>): Promise<void> {
    if (!validChatSessionId(requestId)) throw new Error("Invalid question request ID");
    const response = await this.request(`api/user-questions/requests/${requestId}/submit`, AbortSignal.timeout(8_000), { answers });
    await response.body?.cancel().catch(() => undefined);
  }

  async cancelQuestion(requestId: string): Promise<void> {
    if (!validChatSessionId(requestId)) throw new Error("Invalid question request ID");
    const response = await this.request(`api/user-questions/requests/${requestId}/cancel`, AbortSignal.timeout(8_000), {});
    await response.body?.cancel().catch(() => undefined);
  }

  async availableSkills(): Promise<ChatSkill[]> {
    const response = await this.request("api/skills", AbortSignal.timeout(5_000));
    const skills = await readJson(response, MAX_CATALOG_BYTES);
    if (!Array.isArray(skills)) throw new Error("Jait did not return a skill list");
    const available: ChatSkill[] = [];
    for (const skill of skills as unknown[]) {
      if (!isJsonObject(skill) || skill.enabled !== true || typeof skill.id !== "string") continue;
      // Match the web composer and the gateway's explicit skill token normalization.
      const slug = skill.id.toLowerCase().trim().replace(/[\s_]+/gu, "-").replace(/[^a-z0-9-]/gu, "");
      if (!/^[a-z0-9][a-z0-9-]*$/u.test(slug) || slug.includes(this.token.toLowerCase()) ||
          (this.nodeCredential && slug.includes(this.nodeCredential.toLowerCase()))) continue;
      available.push({
        id: this.sanitizeLabel(skill.id),
        name: (typeof skill.name === "string" && this.sanitizeLabel(skill.name)) || slug,
        description: typeof skill.description === "string" ? this.sanitizeLabel(skill.description) : "",
        command: `/${slug}`,
      });
    }
    return available;
  }

  async send(sessionId: string, content: string, options: SendOptions): Promise<ChatResult> {
    const payload: Record<string, unknown> = {
      sessionId,
      content,
      mode: options.mode ?? "agent",
      runtimeMode: options.runtimeMode ?? "supervised",
      provider: options.provider,
      model: options.model,
    };
    if (options.reasoningEffort !== undefined) {
      payload.reasoningEffort = options.reasoningEffort;
    }
    const response = await this.request("api/chat", options.signal, payload);
    if (!response.headers.get("content-type")?.toLowerCase().startsWith("text/event-stream")) {
      void response.body?.cancel().catch(() => undefined);
      throw new Error("Jait did not return a chat event stream");
    }
    if (response.status !== 202) options.onAdmitted();
    let answer = "";
    let answerLength = 0;
    let thinking = "";
    let queued = false;
    let preview = "";
    const reportContent = () => {
      if (!options.onContent) return;
      const next = this.renderSafe(answer, true);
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
        case "request":
          if (options.onRequest && typeof event.provider === "string") {
            options.onRequest({
              provider: this.sanitizeLabel(event.provider),
              model: typeof event.model === "string" && event.model.trim() ? this.sanitizeLabel(event.model) : undefined,
              mode: typeof event.mode === "string" ? this.sanitizeLabel(event.mode) : undefined,
              runtimeMode: typeof event.runtimeMode === "string" ? this.sanitizeLabel(event.runtimeMode) : undefined,
            });
          }
          break;
        case "thinking":
          if (typeof event.content === "string" && options.onThinking) {
            const appended = event.content.slice(0, MAX_THINKING_CHARACTERS - thinking.length);
            if (appended) {
              thinking += appended;
              options.onThinking(this.renderSafe(thinking, true));
            }
          }
          break;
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
        case "tool_start": {
          report("tool");
          if (options.onTool) {
            const toolName = typeof event.tool === "string"
              ? this.sanitizeLabel(event.tool)
              : typeof event.name === "string"
                ? this.sanitizeLabel(event.name)
                : "tool";
            const callId = typeof event.call_id === "string" ? event.call_id : toolName;
            options.onTool({ callId, tool: toolName || "tool", phase: "start" });
          }
          break;
        }
        case "tool_result": {
          if (options.onTool) {
            const toolName = typeof event.tool === "string" ? this.sanitizeLabel(event.tool) : "tool";
            const callId = typeof event.call_id === "string" ? event.call_id : toolName;
            const message = typeof event.message === "string" ? this.sanitizeLabel(event.message) : undefined;
            options.onTool({
              callId,
              tool: toolName || "tool",
              phase: "result",
              ok: event.ok !== false,
              message,
            });
          }
          break;
        }
        case "context_usage":
          if (
            options.onContextUsage
            && typeof event.total === "number"
            && typeof event.limit === "number"
            && Number.isFinite(event.total)
            && Number.isFinite(event.limit)
            && event.limit > 0
          ) {
            const ratio = typeof event.ratio === "number" && Number.isFinite(event.ratio)
              ? event.ratio
              : event.total / event.limit;
            options.onContextUsage({ total: event.total, limit: event.limit, ratio });
          }
          break;
        case "provider_retry":
          if (options.onNotice && typeof event.message === "string") {
            options.onNotice(this.sanitizeLabel(event.message));
          }
          break;
        case "terminal_notice":
          if (options.onNotice && typeof event.content === "string") {
            options.onNotice(this.sanitizeLabel(event.content));
          }
          break;
        case "approval_required":
          report("permission");
          options.onApprovalRequired?.(this.parseApprovalRequest(event));
          break;
        case "user_question":
          report("question");
          options.onUserQuestion?.(this.parseQuestionRequest(event));
          break;
        case "queued": queued = true; break;
        case "error": throw new Error("The Jait turn failed. Open the session in Jait for details");
        case "done":
          if (queued) return { kind: "queued" };
          if (event.cancelled === true) return { kind: "cancelled" };
          return { kind: "answer", content: this.renderSafe(answer), truncated: answerLength > MAX_RESPONSE_CHARACTERS };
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
