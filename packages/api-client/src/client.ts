import { createMeetingRecordingApi } from "./meeting-recordings.js";
import type {
  SecurityCheckInput, SecurityCheckRun, SecurityWorkbenchHistory, SecurityEngineStatus, SecurityRemediationPlan, SecurityVerificationResult, SecurityFinding,
  SecurityAssessmentHistory,
  SecurityAssessmentRun,
  SecurityScope,
  SecurityScopeInput,
  GatewayStatus,
  ChatMessage,
  ChatUsageHistory,
  ChatUsagePeriod,
  WsEvent,
  WsEventType,
} from "@jait/shared";

export interface JaitClientConfig {
  baseUrl: string;
  wsUrl: string;
  token?: string;
}

export class JaitClient {
  readonly meetingRecordings = createMeetingRecordingApi((path, init) => {
    const headers = new Headers(init?.headers);
    if (this.config.token) headers.set("Authorization", `Bearer ${this.config.token}`);
    return fetch(this.config.baseUrl + path, { ...init, headers, credentials: "include" });
  });

  private config: JaitClientConfig;
  private ws: WebSocket | null = null;
  private eventHandlers = new Map<string, Set<(event: WsEvent) => void>>();

  constructor(config: JaitClientConfig) {
    this.config = config;
  }

  /** Update the auth token (e.g. after login or refresh) */
  setToken(token: string | undefined) {
    this.config.token = token;
  }

  private get headers(): Record<string, string> {
    const h: Record<string, string> = { "Content-Type": "application/json" };
    if (this.config.token) {
      h["Authorization"] = `Bearer ${this.config.token}`;
    }
    return h;
  }

  // --- REST API ---

  private async jsonRequest<T>(path: string, body?: unknown, method?: "DELETE"): Promise<T> {
    const res = await fetch(this.config.baseUrl + path, {
      headers: this.headers, credentials: "include",
      method: method ?? (body === undefined ? "GET" : "POST"),
      ...(body === undefined ? {} : { body: JSON.stringify(body) }),
    });
    const data = await res.json() as T & { error?: string };
    if (!res.ok) throw new Error(data.error ?? "Gateway request failed");
    return data;
  }

  runReview(id: string, worker = false): Promise<import("@jait/shared").RunReview> {
    return worker
      ? this.jsonRequest(`/api/threads/${encodeURIComponent(id)}/review`)
      : this.jsonRequest(`/api/sessions/${encodeURIComponent(id)}/review`);
  }

  createSideQuestion(id: string, worker: boolean): Promise<import("@jait/shared").SessionInfo> {
    return this.jsonRequest(worker ? `/api/threads/${encodeURIComponent(id)}/question` : `/api/sessions/${encodeURIComponent(id)}/fork?kind=side`, {});
  }

  questionSession(id: string): Promise<import("@jait/shared").SessionInfo> {
    return this.jsonRequest(`/api/sessions/${encodeURIComponent(id)}`);
  }

  compareSecurityChecks(beforeRunId: string, afterRunId: string): Promise<import("@jait/shared").SecurityBaselineComparison> { return this.jsonRequest("/api/security/comparisons", {beforeRunId, afterRunId}); }
  securityWorkbench(): Promise<SecurityWorkbenchHistory> { return this.jsonRequest("/api/security/workbench"); }
  securityEngineStatus(): Promise<SecurityEngineStatus[]> { return this.jsonRequest("/api/security/engines"); }
  startSecurityCheck(input: SecurityCheckInput): Promise<SecurityCheckRun> { return this.jsonRequest("/api/security/checks", input); }
  getSecurityCheck(id: string): Promise<SecurityCheckRun> { return this.jsonRequest("/api/security/checks/" + encodeURIComponent(id)); }
  cancelSecurityCheck(id: string): Promise<{ok: boolean}> { return this.jsonRequest("/api/security/checks/" + encodeURIComponent(id) + "/cancel", {}); }
  deleteSecurityCheck(id: string): Promise<{ok: boolean}> { return this.jsonRequest("/api/security/checks/" + encodeURIComponent(id), undefined, "DELETE"); }
  exportSecurityReport(id: string): Promise<Record<string, unknown>> { return this.jsonRequest("/api/security/checks/" + encodeURIComponent(id) + "/report"); }
  getSecurityRemediationPlan(id: string): Promise<SecurityRemediationPlan> { return this.jsonRequest("/api/security/findings/" + encodeURIComponent(id) + "/plan"); }
  verifySecurityFinding(id: string): Promise<SecurityVerificationResult> { return this.jsonRequest("/api/security/findings/" + encodeURIComponent(id) + "/verify", {}); }
  decideSecurityFinding(id: string, disposition: "open" | "accepted-risk" | "false-positive"): Promise<SecurityFinding> { return this.jsonRequest("/api/security/findings/" + encodeURIComponent(id) + "/decision", {disposition}); }
  scheduleSecurityMonitor(input: SecurityCheckInput & {minutes: number}): Promise<{jobId: string; expiresAt: string}> { return this.jsonRequest("/api/security/monitors", input); }

  securityAssessments(): Promise<SecurityAssessmentHistory> {
    return this.jsonRequest("/api/security/assessments");
  }
  createSecurityScope(input: SecurityScopeInput & { sessionId?: string }): Promise<SecurityScope> {
    return this.jsonRequest("/api/security/scopes", input);
  }
  startSecurityAssessment(scopeId: string): Promise<SecurityAssessmentRun> {
    return this.jsonRequest("/api/security/assessments", { scopeId });
  }
  getSecurityAssessment(id: string): Promise<SecurityAssessmentRun> {
    return this.jsonRequest("/api/security/assessments/" + encodeURIComponent(id));
  }
  cancelSecurityAssessment(id: string): Promise<{ ok: boolean }> {
    return this.jsonRequest("/api/security/assessments/" + encodeURIComponent(id) + "/cancel", {});
  }


  async health(): Promise<GatewayStatus> {
    const res = await fetch(`${this.config.baseUrl}/health`, {
      headers: this.headers,
    });
    return (await res.json()) as GatewayStatus;
  }

  async getChatUsageHistory(period: ChatUsagePeriod, signal?: AbortSignal, filters: { provider?: string; model?: string; start?: string; end?: string; all?: boolean } = {}): Promise<ChatUsageHistory> {
    const query = new URLSearchParams({ period });
    for (const [key, value] of Object.entries(filters)) {
      if (value === true) query.set(key, "1");
      else if (typeof value === "string" && value) query.set(key, value);
    }
    const res = await fetch(`${this.config.baseUrl}/api/chat/usage?${query}`, {
      headers: this.headers, credentials: "include", signal,
    });
    if (!res.ok) throw new Error(`Failed to load chat usage (${res.status})`);
    return res.json();
  }

  async getMessages(sessionId: string): Promise<{ messages: ChatMessage[] }> {
    const res = await fetch(
      `${this.config.baseUrl}/api/sessions/${sessionId}/messages`,
      { headers: this.headers },
    );
    return (await res.json()) as { messages: ChatMessage[] };
  }

  async sendMessage(
    sessionId: string,
    content: string,
    onDelta: (delta: string) => void,
    onDone: () => void,
  ): Promise<void> {
    const res = await fetch(`${this.config.baseUrl}/api/chat`, {
      method: "POST",
      headers: this.headers,
      body: JSON.stringify({ content, sessionId }),
    });

    if (!res.ok || !res.body) {
      throw new Error(`Chat request failed: ${res.status}`);
    }

    const reader = res.body.getReader();
    const decoder = new TextDecoder();
    let buffer = "";
    const processLine = (
      line: string,
      onDelta: (delta: string) => void,
      onDone: () => void,
    ) => {
      if (!line.startsWith("data: ")) return;

      let data: {
        type?: string;
        content?: string;
        message?: string;
        session_id?: string;
      };

      try {
        data = JSON.parse(line.slice(6)) as {
          type?: string;
          content?: string;
          message?: string;
          session_id?: string;
        };
      } catch {
        return;
      }

      if (data.type === "token" && data.content) onDelta(data.content);
      if (data.type === "done") onDone();
      if (data.type === "error") {
        throw new Error(data.message ?? "Stream error");
      }
    };

    while (true) {
      const { done, value } = await reader.read();
      if (done) break;

      buffer += decoder.decode(value, { stream: true });
      const lines = buffer.split("\n");
      buffer = lines.pop() ?? "";

      for (const line of lines) {
        processLine(line, onDelta, onDone);
      }
    }

    if (buffer) {
      processLine(buffer, onDelta, onDone);
    }
  }

  // --- WebSocket ---

  connect(sessionId: string, deviceId: string) {
    this.ws = new WebSocket(this.config.wsUrl);

    this.ws.onopen = () => {
      this.ws?.send(
        JSON.stringify({ type: "subscribe", sessionId, deviceId }),
      );
    };

    this.ws.onmessage = (event) => {
      try {
        const wsEvent = JSON.parse(
          typeof event.data === "string" ? event.data : "",
        ) as WsEvent;

        // Fire type-specific handlers
        const handlers = this.eventHandlers.get(wsEvent.type);
        if (handlers) {
          for (const handler of handlers) handler(wsEvent);
        }

        // Fire wildcard handlers
        const wildcardHandlers = this.eventHandlers.get("*");
        if (wildcardHandlers) {
          for (const handler of wildcardHandlers) handler(wsEvent);
        }
      } catch {
        // ignore parse errors
      }
    };

    this.ws.onclose = () => {
      this.ws = null;
    };
  }

  on(type: WsEventType | "*", handler: (event: WsEvent) => void): () => void {
    if (!this.eventHandlers.has(type)) {
      this.eventHandlers.set(type, new Set());
    }
    this.eventHandlers.get(type)!.add(handler);

    return () => {
      this.eventHandlers.get(type)?.delete(handler);
    };
  }

  disconnect() {
    this.ws?.close();
    this.ws = null;
  }
}
