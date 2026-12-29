/**
 * API client for agent threads and providers.
 */

import type { GitStepResult } from './git-api'
import { getAuthToken } from './auth-token'
import { getApiUrl } from '@/lib/gateway-url'
import { getApiErrorMessage } from '@/lib/api-fetch'
import type { UserMessageSegment } from '@/lib/user-message-segments'
import type { JaitTodoWorkAction } from '@jait/shared'
import type { PersonaAgentDraft } from '@/lib/persona-agents'
import type { PlanRunDecision } from '@/lib/plan-run-model'
import type {
  AgentThread,
  AutomationPlan,
  AutomationRepo,
  CreateJaitTodoRequest,
  CreatePlanRequest,
  CreateReminderRequest,
  CreateRepoProposalRequest,
  CreateRepoRequest,
  CreateThreadRequest,
  CreateUserSecretRequest,
  GenerateJaitTodosRequest,
  GeneratePlanTasksRequest,
  JaitTodo,
  OrchestrationAttemptView,
  OrchestrationIntegrationView,
  OrchestrationRunView,
  PlanTask,
  PlanTemplate,
  ProviderAuthStatus,
  ProviderId,
  ProviderInfo,
  ProviderLoginResult,
  ProviderLoginTerminalUpdate,
  ProviderLogoutResult,
  ProviderModelInfo,
  ProviderUpdateResult,
  RemoteProviderInfo,
  ReminderRecord,
  ReminderSnapshot,
  RepoProposal,
  RuntimeMode,
  ThreadActivity,
  ThreadActivityPage,
  UpdateJaitTodoRequest,
  UpdatePlanRequest,
  UpdateReminderRequest,
  UpdateRepoProposalRequest,
  UpdateRepoRequest,
  UpdateThreadRequest,
  UserSecretRecord,
} from '@jait/shared'

export interface PlanRunCleanupResult { removed: string[]; kept: string[]; deletedBranches: string[] }
export interface PlanRunApplyResult {
  runId: string
  branch: string
  targetBranch: string
  merged: boolean
  head: string
  cleanup: PlanRunCleanupResult | null
}

export interface GithubIntakeRule { repository: string; sender: string; event: string; action: string }
export interface GithubIntakeDecision { id: string; event: string; action: string; repository: string; sender: string; result: string; reason: string; createdAt: string }
export interface GithubIntakeState { mode: 'observe'; rules: GithubIntakeRule[]; decisions: GithubIntakeDecision[] }

const API_URL = getApiUrl()

export class TodoWorkConflictError extends Error {}

/** The gateway answers failed run requests with { error }. Fall back to the status when it does not. */
async function planRunErrorMessage(res: Response, fallback: string): Promise<string> {
  const body = await res.json().catch(() => null) as { error?: unknown } | null
  return typeof body?.error === 'string' && body.error ? body.error : `${fallback}: ${res.statusText || res.status}`
}

// ── Types ────────────────────────────────────────────────────────────

export type {
  AgentThread,
  AutomationPlan,
  AutomationRepo,
  CreateJaitTodoRequest,
  CreatePlanRequest,
  CreateReminderRequest,
  CreateRepoProposalRequest,
  CreateRepoRequest,
  CreateThreadRequest,
  CreateUserSecretRequest,
  GenerateJaitTodosRequest,
  GeneratePlanTasksRequest,
  JaitTodo,
  PlanStatus,
  PlanTask,
  PlanTaskStatus,
  ProviderAuthStatus,
  ProviderId,
  ProviderInfo,
  ProviderLoginResult,
  ProviderLogoutResult,
  ProviderModelInfo,
  ProviderUpdateResult,
  RemoteProviderInfo,
  ReminderRecord,
  ReminderSnapshot,
  RepoProposal,
  RuntimeMode,
  ThreadActivity,
  ThreadKind,
  ThreadStatus,
  UpdateJaitTodoRequest,
  UpdatePlanRequest,
  UpdateReminderRequest,
  UpdateRepoProposalRequest,
  UpdateRepoRequest,
  UpdateThreadRequest,
  UserSecretRecord,
} from '@jait/shared'

export interface ProviderAccount {
  id: string
  userId: string
  providerType: string
  nodeId: string
  label: string
  createdAt: string
  updatedAt: string
}

export interface ProviderAccountType {
  providerType: string
  name: string
  description: string
  version?: string
  distribution?: 'binary' | 'npx' | 'uvx'
  icon?: string
  website?: string
  repository?: string
}

type ProviderModelsResponse = {
  models: ProviderModelInfo[]
  recentModels?: string[]
  currentBackend?: string
}

export interface ThreadReferencedFile {
  path: string
  name: string
}

export interface ThreadMessageMetadata {
  attachments?: string[]
  displayContent?: string
  referencedFiles?: ThreadReferencedFile[]
  displaySegments?: UserMessageSegment[]
}

/**
 * Provider/model/effort/runtime a thread turn should run with. Sent only
 * when continuing an existing thread with a selection picked in its
 * composer; an explicit null model/effort means that provider's default.
 * Omitting the fields keeps the thread's stored selection.
 */
export interface ThreadTurnSelectionFields {
  providerId?: ProviderId
  model?: string | null
  reasoningEffort?: string | null
  runtimeMode?: RuntimeMode
}

export interface StartThreadOptions extends ThreadTurnSelectionFields {
  message?: string
  titlePrefix?: string
  titleTask?: string
  cloneToGateway?: boolean
  repoUrl?: string
  attachments?: string[]
  displayContent?: string
  referencedFiles?: ThreadReferencedFile[]
  displaySegments?: UserMessageSegment[]
}

export interface CreateThreadPrRequest {
  commitMessage?: string
  baseBranch?: string
}

export interface CreateThreadPrResponse {
  message?: string
  error?: string
  prUrl?: string | null
  result: GitStepResult
  thread?: AgentThread
  pushFailed?: boolean
  resumed?: boolean
}

// ── Agent GitHub Apps ────────────────────────────────────────────────
//
// Each persistent agent can own its own GitHub App so commits, pull requests
// and reviews are authored by the agent bot instead of the operator account.

export type AgentGithubAppStatus = 'awaiting_installation' | 'connected' | 'error' | 'revoked'

export interface AgentGithubAppConnection {
  agentId: string
  appId: string | null
  appSlug: string | null
  appName: string | null
  clientId: string | null
  installationId: string | null
  accountLogin: string | null
  accountType: string | null
  botLogin: string | null
  repositorySelection: string | null
  permissions: Record<string, string> | null
  status: AgentGithubAppStatus
  createdAt: string
  updatedAt: string
  installedAt: string | null
  lastVerifiedAt: string | null
  lastError: string | null
  hasPrivateKey: boolean
  manifestState?: string | null
}

export interface AgentGithubAppState {
  connection: AgentGithubAppConnection | null
  webhookSecretAvailable: boolean
  installationFlow?: 'stateful'
}

export interface AgentGithubAppInstallationStart {
  state: string
  installUrl: string
}

export interface AgentGithubAppSetupStart {
  agentId: string
  state: string
  postUrl: string
  redirectUrl: string
  manifest: Record<string, unknown>
  hasCredentials: boolean
}

export interface AgentGithubAppVerifyResult {
  connection: AgentGithubAppConnection
  app: { id: string; slug: string; name: string; owner: string | null } | null
}

export interface AgentGithubAppTestResult {
  ok: true
  botLogin: string | null
  accountLogin: string | null
  repositoryCount: number
  sampleRepositories: string[]
  permissions: Record<string, string> | null
  repositorySelection: string | null
  tokenExpiresAt: string
  tokenPrefix: string
}

export interface AgentGithubAppOverview {
  connections: AgentGithubAppConnection[]
  webhookUrl: string
  configured: number
}

export type PersonaSelfCheckChoice = 'idle' | 'work' | 'adjust' | 'clarify' | 'review' | 'update'

export type PersonaSelfCheckResult =
  | { status: 'started'; choice: Exclude<PersonaSelfCheckChoice, 'idle'>; threadId: string }
  | { status: 'idle'; choice: PersonaSelfCheckChoice }
  | { status: 'busy' }
  | { status: 'in_progress' }
  | { status: 'paused' }
  | { status: 'waiting'; reason?: string }
  | { status: 'skipped'; reason?: string }

export interface PersonaSelfCheckAllResult {
  status: 'started'
  queued: number
  skippedPaused: number
  skippedBusy: number
  skippedInProgress: number
}

// ── API Client ───────────────────────────────────────────────────────

export class AgentsApi {
  private getToken(): string | null {
    return getAuthToken()
  }

  private getHeaders(withJsonBody = false): HeadersInit {
    const headers: HeadersInit = {}
    if (withJsonBody) {
      headers['Content-Type'] = 'application/json'
    }
    const token = this.getToken()
    if (token) {
      headers['Authorization'] = `Bearer ${token}`
    }
    return headers
  }

  // ── Providers ──────────────────────────────────────────────────

  async listProviderAccounts(): Promise<{ accounts: ProviderAccount[]; providerTypes: ProviderAccountType[] }> {
    const res = await fetch(`${API_URL}/api/provider-accounts`, { headers: this.getHeaders() })
    if (!res.ok) throw new Error(await getApiErrorMessage(res, 'Failed to list provider accounts'))
    return res.json() as Promise<{ accounts: ProviderAccount[]; providerTypes: ProviderAccountType[] }>
  }

  async createProviderAccount(providerType: string, label: string, nodeId = "gateway"): Promise<ProviderAccount> {
    const res = await fetch(`${API_URL}/api/provider-accounts`, {
      method: 'POST',
      headers: this.getHeaders(true),
      body: JSON.stringify({ providerType, label, nodeId }),
    })
    if (!res.ok) throw new Error(await getApiErrorMessage(res, 'Failed to create provider account'))
    const data = await res.json().catch(() => null) as { account?: ProviderAccount } | null
    if (!data?.account) throw new Error('Failed to create provider account: the gateway returned an invalid response')
    this._providersInflight = null
    return data.account
  }

  async connectOpenCodeGo(accountId: string, apiKey: string): Promise<void> {
    const res = await fetch(`${API_URL}/api/provider-accounts/${encodeURIComponent(accountId)}/opencode-go`, {
      method: 'POST', headers: this.getHeaders(true), body: JSON.stringify({ apiKey }),
    })
    const data = await res.json().catch(() => null) as {error?: string} | null
    if (!res.ok) throw new Error(data?.error ?? 'Could not connect OpenCode Go')
    this._providersInflight = null
  }

  async renameProviderAccount(accountId: string, label: string): Promise<ProviderAccount> {
    const res = await fetch(`${API_URL}/api/provider-accounts/${accountId}`, {
      method: 'PATCH',
      headers: this.getHeaders(true),
      body: JSON.stringify({ label }),
    })
    const data = await res.json().catch(() => null) as { account?: ProviderAccount; error?: string } | null
    if (!res.ok || !data?.account) throw new Error(data?.error ?? `Failed to rename provider account: ${res.statusText}`)
    this._providersInflight = null
    return data.account
  }

  async deleteProviderAccount(accountId: string): Promise<void> {
    const res = await fetch(`${API_URL}/api/provider-accounts/${accountId}`, {
      method: 'DELETE',
      headers: this.getHeaders(),
    })
    if (!res.ok) {
      const data = await res.json().catch(() => null) as { error?: string } | null
      throw new Error(data?.error ?? `Failed to delete provider account: ${res.statusText}`)
    }
    this._providersInflight = null
  }

  private _providersInflight: Promise<{ providers: ProviderInfo[]; remoteProviders: RemoteProviderInfo[] }> | null = null
  private _providersCachedAt = 0

  async listProviders(force = false): Promise<{ providers: ProviderInfo[]; remoteProviders: RemoteProviderInfo[] }> {
    // Deduplicate: reuse in-flight request or recent cache (30s TTL). The server
    // now serves this from a cache, so a longer client TTL is safe.
    const now = Date.now()
    if (!force && this._providersInflight && now - this._providersCachedAt < 30_000) {
      return this._providersInflight
    }
    this._providersCachedAt = now
    const request = (async () => {
      // A fresh request re-probes provider CLIs on the gateway (probe window is
      // 20s server-side), so the client must wait longer than that or it aborts
      // mid-probe and surfaces an error instead of the result.
      const res = await fetch(`${API_URL}/api/providers${force ? '?fresh=1' : ''}`, {
        headers: this.getHeaders(),
        signal: AbortSignal.timeout(force ? 45_000 : 15_000),
      })
      if (!res.ok) throw new Error(`Failed to list providers: ${res.statusText}`)
      const data = await res.json() as { providers: ProviderInfo[]; remoteProviders?: RemoteProviderInfo[] }
      return { providers: data.providers, remoteProviders: data.remoteProviders ?? [] }
    })()
    this._providersInflight = request
    request.catch(() => {
      // A newer refresh can replace this request before it fails.
      if (this._providersInflight !== request) return
      this._providersInflight = null
      this._providersCachedAt = 0
    })
    return request
  }

  /** Refresh connected nodes without forcing expensive gateway CLI auth probes. */
  async listProvidersLive(): Promise<{ providers: ProviderInfo[]; remoteProviders: RemoteProviderInfo[] }> {
    this._providersInflight = null
    this._providersCachedAt = 0
    return this.listProviders(false)
  }

  /** Force-refresh providers (bypasses the dedup cache and re-probes server-side). */
  async listProvidersFresh(): Promise<{ providers: ProviderInfo[]; remoteProviders: RemoteProviderInfo[] }> {
    this._providersInflight = null
    this._providersCachedAt = 0
    return this.listProviders(true)
  }

  async getProviderAuthStatus(providerId: ProviderId): Promise<ProviderAuthStatus> {
    const res = await fetch(`${API_URL}/api/providers/${providerId}/auth/status`, {
      headers: this.getHeaders(),
    })
    if (!res.ok) throw new Error(`Failed to get provider auth status: ${res.statusText}`)
    return res.json() as Promise<ProviderAuthStatus>
  }

  async startProviderLogin(providerId: ProviderId): Promise<ProviderLoginResult> {
    const res = await fetch(`${API_URL}/api/providers/${providerId}/auth/login`, {
      method: 'POST',
      headers: this.getHeaders(true),
      body: JSON.stringify({}),
    })
    const data = await res.json().catch(() => null) as ProviderLoginResult | { error?: string } | null
    if (!res.ok) {
      const message = data && 'message' in data && typeof data.message === 'string'
        ? data.message
        : data && 'error' in data && typeof data.error === 'string'
          ? data.error
          : `Failed to start provider login: ${res.statusText}`
      throw new Error(message)
    }
    return data as ProviderLoginResult
  }

  private loginTerminalUrl(providerId: ProviderId, terminalId: string): string {
    return `${API_URL}/api/providers/${encodeURIComponent(providerId)}/auth/login/terminal/${encodeURIComponent(terminalId)}`
  }

  async readProviderLoginTerminal(providerId: ProviderId, terminalId: string, cursor: number, signal: AbortSignal): Promise<ProviderLoginTerminalUpdate> {
    const res = await fetch(`${this.loginTerminalUrl(providerId, terminalId)}?cursor=${cursor}`, {
      headers: this.getHeaders(), signal,
    })
    if (!res.ok) throw new Error('The OpenCode login terminal is unavailable. Close it and try again.')
    return res.json() as Promise<ProviderLoginTerminalUpdate>
  }

  async updateProviderLoginTerminal(providerId: ProviderId, terminalId: string, update: { data: string } | { cols: number; rows: number }, signal: AbortSignal): Promise<void> {
    const res = await fetch(this.loginTerminalUrl(providerId, terminalId), {
      method: 'POST', headers: this.getHeaders(true), body: JSON.stringify(update), signal,
    })
    if (!res.ok) throw new Error('Could not send input to OpenCode.')
  }

  async closeProviderLoginTerminal(providerId: ProviderId, terminalId: string): Promise<void> {
    await fetch(this.loginTerminalUrl(providerId, terminalId), {
      method: 'DELETE', headers: this.getHeaders(), keepalive: true,
    })
  }

  async updateProvider(providerId: ProviderId): Promise<ProviderUpdateResult> {
    const res = await fetch(`${API_URL}/api/providers/${providerId}/update`, {
      method: 'POST',
      headers: this.getHeaders(true),
      body: JSON.stringify({}),
    })
    const data = await res.json().catch(() => null) as ProviderUpdateResult | { error?: string } | null
    if (!res.ok) {
      const message = data && 'message' in data && typeof data.message === 'string'
        ? data.message
        : data && 'error' in data && typeof data.error === 'string'
          ? data.error
          : `Failed to update provider: ${res.statusText}`
      throw new Error(message)
    }
    return data as ProviderUpdateResult
  }

  async logoutProvider(providerId: ProviderId): Promise<ProviderLogoutResult> {
    const res = await fetch(`${API_URL}/api/providers/${providerId}/auth/logout`, {
      method: 'POST',
      headers: this.getHeaders(true),
      body: JSON.stringify({}),
    })
    const data = await res.json().catch(() => null) as ProviderLogoutResult | { error?: string } | null
    if (!res.ok) {
      const message = data && 'message' in data && typeof data.message === 'string'
        ? data.message
        : data && 'error' in data && typeof data.error === 'string'
          ? data.error
          : `Failed to log out provider: ${res.statusText}`
      throw new Error(message)
    }
    return data as ProviderLogoutResult
  }

  async sendProviderLoginInput(providerId: ProviderId, code: string): Promise<void> {
    const res = await fetch(`${API_URL}/api/providers/${providerId}/auth/login/input`, {
      method: 'POST',
      headers: this.getHeaders(true),
      body: JSON.stringify({ code }),
    })
    if (!res.ok) {
      const data = await res.json().catch(() => null) as { error?: string } | null
      throw new Error(data?.error ?? `Failed to send login code: ${res.statusText}`)
    }
  }

  private _modelsInflight = new Map<string, Promise<ProviderModelsResponse>>()
  private _modelsCache = new Map<string, { result: ProviderModelsResponse; cachedAt: number }>()

  /** Drop the in-memory model cache so the next fetch pulls a fresh catalogue. */
  resetProviderModels(): void {
    this._modelsInflight.clear()
    this._modelsCache.clear()
  }

  async refreshProviderModels(providerId: ProviderId, nodeId?: string | null): Promise<ProviderModelsResponse> {
    const response = await fetch(`${API_URL}/api/providers/models/reset`, {
      method: 'POST',
      headers: this.getHeaders(),
    })
    if (!response.ok) throw new Error(`Failed to refresh models: ${response.statusText}`)
    this.resetProviderModels()
    return this.listProviderModels(providerId, nodeId, providerId === 'jait')
  }

  async listProviderModels(providerId: ProviderId, nodeId?: string | null, refreshOllama = false): Promise<ProviderModelsResponse> {
    const effectiveNodeId = providerId === 'jait' ? 'gateway' : nodeId?.trim() || 'gateway'
    const cacheKey = `${providerId}:${effectiveNodeId}`
    // Pending discovery can take longer than the cache TTL (remote CLI probes
    // allow 90 seconds). Always share it until it settles.
    const existing = this._modelsInflight.get(cacheKey)
    if (existing) return existing
    const cached = this._modelsCache.get(cacheKey)
    // Catalogues are stable across chat switches; explicit refresh/login flows
    // can invalidate them through resetProviderModels().
    if (cached && Date.now() - cached.cachedAt < 5 * 60_000) return cached.result

    const promise = (async () => {
      const query = effectiveNodeId === 'gateway'
        ? refreshOllama ? '?refresh=true' : ''
        : `?nodeId=${encodeURIComponent(effectiveNodeId)}`
      const res = await fetch(`${API_URL}/api/providers/${providerId}/models${query}`, {
        headers: this.getHeaders(),
        ...(providerId === 'jait' ? { cache: 'no-store' } : {}),
      })
      if (!res.ok) {
        const err = await res.json().catch(() => ({})) as { error?: string; message?: string }
        throw new Error(err.error || err.message || `Failed to list models: ${res.statusText}`)
      }
      return res.json() as Promise<ProviderModelsResponse>
    })()
    this._modelsInflight.set(cacheKey, promise)
    void promise.then((result) => {
      // Reset/refresh may have started a replacement while this was pending.
      if (this._modelsInflight.get(cacheKey) !== promise) return
      this._modelsInflight.delete(cacheKey)
      this._modelsCache.set(cacheKey, { result, cachedAt: Date.now() })
    }, () => {
      if (this._modelsInflight.get(cacheKey) !== promise) return
      this._modelsInflight.delete(cacheKey)
    })
    return promise
  }

  // ── Threads CRUD ───────────────────────────────────────────────

  async responsibilities<T>(agentId: string, body?: Record<string, unknown>, signal?: AbortSignal): Promise<T> {
    const response = await fetch(`${API_URL}/api/persona-agents/${encodeURIComponent(agentId)}/subscriptions`, {
      method: body ? 'POST' : 'GET', headers: this.getHeaders(!!body), body: JSON.stringify(body), signal,
    })
    if (!body && response.status === 404) return null as T
    if (!response.ok) throw new Error(response.status === 409 ? 'Work changed. Refresh and try again.' : 'Check the source, team membership and agent permissions.')
    return response.json()
  }

  async listPersonaAgents(): Promise<PersonaAgentDraft[]> {
    const res = await fetch(`${API_URL}/api/persona-agents`, { headers: this.getHeaders() })
    if (!res.ok) throw new Error(`Failed to load agents: ${res.statusText}`)
    const data = await res.json() as { agents: PersonaAgentDraft[] }
    return data.agents
  }

  async openPersonaChat(id: string): Promise<{ sessionId: string; projectId: string | null }> {
    const res = await fetch(`${API_URL}/api/persona-agents/${encodeURIComponent(id)}/chat`, {
      method: 'POST', headers: this.getHeaders(),
    })
    if (!res.ok) throw new Error('Could not open agent chat')
    return res.json()
  }

  async savePersonaAgent(agent: PersonaAgentDraft): Promise<PersonaAgentDraft> {
    const res = await fetch(`${API_URL}/api/persona-agents/${encodeURIComponent(agent.id)}`, {
      method: 'PUT', headers: this.getHeaders(true), body: JSON.stringify({ ...agent, checkHistory: undefined }),
    })
    if (!res.ok) throw new Error((await res.json().catch(() => ({})) as { error?: string }).error || `Failed to save agent: ${res.statusText}`)
    return res.json() as Promise<PersonaAgentDraft>
  }

  async deletePersonaAgent(id: string): Promise<void> {
    const res = await fetch(`${API_URL}/api/persona-agents/${encodeURIComponent(id)}`, {
      method: 'DELETE', headers: this.getHeaders(),
    })
    if (!res.ok) throw new Error(`Failed to delete agent: ${res.statusText}`)
  }

  async triggerPersonaSelfCheck(id: string): Promise<PersonaSelfCheckResult> {
    const res = await fetch(`${API_URL}/api/persona-agents/${encodeURIComponent(id)}/self-check`, {
      method: 'POST', headers: this.getHeaders(),
    })
    if (!res.ok) throw new Error(await getApiErrorMessage(res, 'Could not run agent self-check'))
    return res.json() as Promise<PersonaSelfCheckResult>
  }

  async triggerAllPersonaSelfChecks(): Promise<PersonaSelfCheckAllResult> {
    const res = await fetch(`${API_URL}/api/persona-agents/self-check`, {
      method: 'POST', headers: this.getHeaders(),
    })
    if (!res.ok) throw new Error(await getApiErrorMessage(res, 'Could not run agent self-checks'))
    return res.json() as Promise<PersonaSelfCheckAllResult>
  }

  // ── Agent GitHub Apps ──────────────────────────────────────────

  private githubAppPath(agentId: string, suffix = ''): string {
    return `${API_URL}/api/agents/${encodeURIComponent(agentId)}/github-app${suffix}`
  }

  /** Read the raw `detail` error body the GitHub App routes return. */
  private async githubAppError(res: Response, fallback: string): Promise<Error> {
    const data = await res.json().catch(() => null) as { detail?: string; error?: string } | null
    return new Error(data?.detail ?? data?.error ?? fallback)
  }

  async listAgentGithubApps(): Promise<AgentGithubAppOverview> {
    const res = await fetch(`${API_URL}/api/github-apps`, { headers: this.getHeaders() })
    if (!res.ok) throw await this.githubAppError(res, `Failed to list GitHub App connections: ${res.statusText}`)
    return res.json() as Promise<AgentGithubAppOverview>
  }

  async getGithubIntake(agentId: string): Promise<GithubIntakeState> {
    const res = await fetch(this.githubAppPath(agentId, '/intake'), { headers: this.getHeaders() })
    if (!res.ok) throw await this.githubAppError(res, 'Could not load GitHub event intake')
    return res.json() as Promise<GithubIntakeState>
  }

  async saveGithubIntake(agentId: string, rules: GithubIntakeRule[]): Promise<void> {
    const res = await fetch(this.githubAppPath(agentId, '/intake'), { method: 'PUT', headers: this.getHeaders(true), body: JSON.stringify({ rules }) })
    if (!res.ok) throw await this.githubAppError(res, 'Could not save GitHub event rules')
  }

  async getAgentGithubApp(agentId: string): Promise<AgentGithubAppState> {
    const res = await fetch(this.githubAppPath(agentId), { headers: this.getHeaders() })
    if (!res.ok) throw await this.githubAppError(res, `Failed to read the GitHub App connection: ${res.statusText}`)
    const state = await res.json() as AgentGithubAppState
    // Only an explicit server capability selects the native issuance flow.
    return { connection: state.connection, webhookSecretAvailable: state.webhookSecretAvailable,
      ...(res.headers.get('x-jait-github-installation-flow') === 'stateful' ? { installationFlow: 'stateful' as const } : {}) }
  }

  async startAgentGithubAppInstallation(agentId: string): Promise<AgentGithubAppInstallationStart> {
    const res = await fetch(this.githubAppPath(agentId, '/installation-url'), { method: 'POST', headers: this.getHeaders() })
    if (!res.ok) throw await this.githubAppError(res, `Failed to start the GitHub App installation: ${res.statusText}`)
    const result = await res.json() as AgentGithubAppInstallationStart
    const url = new URL(result.installUrl)
    if (typeof result.state !== 'string' || !result.state || url.origin !== 'https://github.com'
      || url.username || url.password || url.hash || !/^\/apps\/[a-zA-Z0-9-]+\/installations\/new$/.test(url.pathname)
      || [...url.searchParams.keys()].length !== 1 || url.searchParams.get('state') !== result.state) {
      throw new Error('Invalid GitHub installation URL')
    }
    return result
  }

  /** Register a brand-new App through GitHub's manifest flow for this agent. */
  async startAgentGithubAppSetup(agentId: string, params: { appName: string; organization?: string | null; description?: string; homepage?: string }): Promise<AgentGithubAppSetupStart> {
    const res = await fetch(this.githubAppPath(agentId, '/setup'), {
      method: 'POST', headers: this.getHeaders(true), body: JSON.stringify(params),
    })
    if (!res.ok) throw await this.githubAppError(res, `Failed to start GitHub App setup: ${res.statusText}`)
    return res.json() as Promise<AgentGithubAppSetupStart>
  }

  /** Bind an App the operator already created in GitHub (app id + private key). */
  async saveAgentGithubAppManual(agentId: string, params: { appId: string; privateKey: string; appSlug?: string | null; appName?: string | null }): Promise<AgentGithubAppConnection> {
    const res = await fetch(this.githubAppPath(agentId, '/manual'), {
      method: 'POST', headers: this.getHeaders(true), body: JSON.stringify(params),
    })
    if (!res.ok) throw await this.githubAppError(res, `Failed to save the GitHub App: ${res.statusText}`)
    const data = await res.json() as { connection: AgentGithubAppConnection }
    return data.connection
  }

  async attachAgentGithubAppInstallation(agentId: string, installationId: string): Promise<AgentGithubAppConnection> {
    const res = await fetch(this.githubAppPath(agentId, '/installation'), {
      method: 'POST', headers: this.getHeaders(true), body: JSON.stringify({ installationId }),
    })
    if (!res.ok) throw await this.githubAppError(res, `Failed to bind the GitHub App installation: ${res.statusText}`)
    const data = await res.json() as { connection: AgentGithubAppConnection }
    return data.connection
  }

  async verifyAgentGithubApp(agentId: string): Promise<AgentGithubAppVerifyResult> {
    const res = await fetch(this.githubAppPath(agentId, '/verify'), { method: 'POST', headers: this.getHeaders() })
    if (!res.ok) throw await this.githubAppError(res, `Failed to verify the GitHub App: ${res.statusText}`)
    return res.json() as Promise<AgentGithubAppVerifyResult>
  }

  /** End-to-end proof: mint an installation token and list repositories with it. */
  async testAgentGithubApp(agentId: string): Promise<AgentGithubAppTestResult> {
    const res = await fetch(this.githubAppPath(agentId, '/test'), { method: 'POST', headers: this.getHeaders() })
    if (!res.ok) throw await this.githubAppError(res, `GitHub App test failed: ${res.statusText}`)
    return res.json() as Promise<AgentGithubAppTestResult>
  }

  async disconnectAgentGithubApp(agentId: string): Promise<void> {
    const res = await fetch(this.githubAppPath(agentId), { method: 'DELETE', headers: this.getHeaders() })
    if (!res.ok) throw await this.githubAppError(res, `Failed to disconnect the GitHub App: ${res.statusText}`)
  }

  async listThreads(sessionId?: string): Promise<AgentThread[]> {
    const data = await this.listThreadsPage({ sessionId })
    return data.threads
  }

  async listThreadsPage(options: { sessionId?: string; limit?: number } = {}): Promise<{ threads: AgentThread[]; hasMore: boolean }> {
    const params = new URLSearchParams()
    if (options.sessionId) params.set('sessionId', options.sessionId)
    if (typeof options.limit === 'number') params.set('limit', String(options.limit))
    const query = params.toString()
    const res = await fetch(`${API_URL}/api/threads${query ? `?${query}` : ''}`, {
      headers: this.getHeaders(),
    })
    if (!res.ok) throw new Error(`Failed to list threads: ${res.statusText}`)
    const data = await res.json() as { threads: AgentThread[]; hasMore?: boolean }
    return { threads: data.threads, hasMore: Boolean(data.hasMore) }
  }

  async getThread(id: string): Promise<AgentThread> {
    const res = await fetch(`${API_URL}/api/threads/${id}`, {
      headers: this.getHeaders(),
    })
    if (!res.ok) throw new Error(`Failed to get thread: ${res.statusText}`)
    return res.json() as Promise<AgentThread>
  }

  async createThread(params: CreateThreadRequest): Promise<AgentThread> {
    const res = await fetch(`${API_URL}/api/threads`, {
      method: 'POST',
      headers: this.getHeaders(true),
      body: JSON.stringify(params),
    })
    if (!res.ok) throw new Error(`Failed to create thread: ${res.statusText}`)
    return res.json() as Promise<AgentThread>
  }

  async updateThread(id: string, params: UpdateThreadRequest): Promise<AgentThread> {
    const res = await fetch(`${API_URL}/api/threads/${id}`, {
      method: 'PATCH',
      headers: this.getHeaders(true),
      body: JSON.stringify(params),
    })
    if (!res.ok) throw new Error(`Failed to update thread: ${res.statusText}`)
    return res.json() as Promise<AgentThread>
  }

  async deleteThread(id: string): Promise<void> {
    const res = await fetch(`${API_URL}/api/threads/${id}`, {
      method: 'DELETE',
      headers: this.getHeaders(),
    })
    if (!res.ok) throw new Error(`Failed to delete thread: ${res.statusText}`)
  }

  // ── Lifecycle ──────────────────────────────────────────────────

  async resumeThread(
    id: string,
    options?: ThreadTurnSelectionFields & { message?: string; displayContent?: string },
  ): Promise<AgentThread> {
    const res = await fetch(`${API_URL}/api/threads/${id}/resume`, {
      method: 'POST', headers: this.getHeaders(true),
      body: JSON.stringify(options ?? {}),
    })
    if (!res.ok) {
      const body = await res.json().catch(() => ({}))
      throw new Error(body.error || 'Could not resume agent work')
    }
    return res.json() as Promise<AgentThread>
  }

  async startThread(id: string, options?: string | StartThreadOptions): Promise<AgentThread> {
    // Accept plain string (message) for backwards compat, or options object
    const body = typeof options === 'string'
      ? { message: options }
      : options ?? {}
    const res = await fetch(`${API_URL}/api/threads/${id}/start`, {
      method: 'POST',
      headers: this.getHeaders(true),
      body: JSON.stringify(body),
    })
    if (!res.ok) {
      const err = await res.json().catch(() => ({})) as Record<string, unknown>
      const error = new Error((err.error as string) || `Failed to start thread: ${res.statusText}`) as Error & { code?: string }
      if (err.code) error.code = err.code as string
      throw error
    }
    return res.json() as Promise<AgentThread>
  }

  async sendTurn(id: string, options: string | ({ message: string } & ThreadMessageMetadata & ThreadTurnSelectionFields)): Promise<void> {
    const body = typeof options === 'string'
      ? { message: options }
      : options
    const res = await fetch(`${API_URL}/api/threads/${id}/send`, {
      method: 'POST',
      headers: this.getHeaders(true),
      body: JSON.stringify(body),
    })
    if (!res.ok) {
      const body = await res.json().catch(() => ({})) as Record<string, unknown>
      throw new Error(typeof body.error === 'string' ? body.error : `Failed to send turn: ${res.statusText}`)
    }
  }

  async steerThread(id: string, message: string): Promise<void> {
    const res = await fetch(`${API_URL}/api/threads/${id}/steer`, {
      method: 'POST',
      headers: this.getHeaders(true),
      body: JSON.stringify({ message }),
    })
    if (!res.ok) {
      const err = await res.json().catch(() => ({})) as Record<string, unknown>
      const details = typeof err.details === 'string' ? err.details : null
      const error = typeof err.error === 'string' ? err.error : null
      throw new Error(details || error || `Failed to steer thread: ${res.statusText}`)
    }
  }

  async stopThread(id: string): Promise<void> {
    const res = await fetch(`${API_URL}/api/threads/${id}/stop`, {
      method: 'POST',
      headers: this.getHeaders(),
    })
    if (!res.ok) throw new Error(`Failed to stop thread: ${res.statusText}`)
  }

  async interruptThread(id: string): Promise<void> {
    const res = await fetch(`${API_URL}/api/threads/${id}/interrupt`, {
      method: 'POST',
      headers: this.getHeaders(),
    })
    if (!res.ok) throw new Error(`Failed to interrupt thread: ${res.statusText}`)
  }

  async approveToolCall(id: string, requestId: string, approved: boolean): Promise<void> {
    const res = await fetch(`${API_URL}/api/threads/${id}/approve`, {
      method: 'POST',
      headers: this.getHeaders(true),
      body: JSON.stringify({ requestId, approved }),
    })
    if (!res.ok) {
      const body = await res.json().catch(() => null) as { error?: unknown } | null
      const detail = typeof body?.error === 'string' ? body.error : `${res.status} ${res.statusText}`.trim()
      throw new Error(`Failed to submit approval response: ${detail}`)
    }
  }

  async createPullRequest(id: string, params: CreateThreadPrRequest): Promise<CreateThreadPrResponse> {
    const res = await fetch(`${API_URL}/api/threads/${id}/create-pr`, {
      method: 'POST',
      headers: this.getHeaders(true),
      body: JSON.stringify(params),
    })
    if (!res.ok) {
      const err = await res.json().catch(() => ({})) as Record<string, unknown>
      throw new Error((err.error as string) || `Failed to create pull request: ${res.statusText}`)
    }
    return res.json() as Promise<CreateThreadPrResponse>
  }

  // ── Activities ─────────────────────────────────────────────────

  async getAgentRuntime(kind: 'sessions' | 'threads', id: string): Promise<import('@jait/shared').AgentRuntime> {
    const res = await fetch(`${API_URL}/api/${kind}/${encodeURIComponent(id)}/runtime`, { headers: this.getHeaders() })
    if (!res.ok) throw new Error('Could not load agent activity')
    return res.json() as Promise<import('@jait/shared').AgentRuntime>
  }

  async cancelAgentSession(id: string): Promise<void> {
    const res = await fetch(`${API_URL}/api/sessions/${encodeURIComponent(id)}/cancel`, { method: 'POST', headers: this.getHeaders() })
    if (!res.ok) throw new Error('Could not stop agent chat')
  }

  async getActivities(threadId: string, limit?: number): Promise<ThreadActivity[]> {
    const params = typeof limit === 'number' ? `?limit=${limit}` : ''
    const res = await fetch(`${API_URL}/api/threads/${threadId}/activities${params}`, {
      headers: this.getHeaders(),
    })
    if (!res.ok) throw new Error(`Failed to get activities: ${res.statusText}`)
    const data = await res.json() as { activities: ThreadActivity[] }
    return data.activities
  }

  async getActivityPage(threadId: string, before?: string, signal?: AbortSignal): Promise<ThreadActivityPage> {
    const params = new URLSearchParams({ view: 'transcript', context: 'deferred' })
    if (before) params.set('before', before)
    const res = await fetch(`${API_URL}/api/threads/${encodeURIComponent(threadId)}/activities?${params}`, {
      headers: this.getHeaders(),
      signal,
    })
    if (!res.ok) throw new Error(`Failed to load thread history: ${res.statusText}`)
    const page = await res.json() as { activities: ThreadActivity[]; olderCursor?: string | null; latestTodo?: ThreadActivity | null }
    if (page.olderCursor === undefined) {
      // Older gateways return the complete activity list in newest-first order.
      return { activities: page.activities.reverse(), olderCursor: null }
    }
    return { ...page, olderCursor: page.olderCursor }
  }

  async getThreadContext(threadId: string, activityId: string): Promise<Record<string, unknown>> {
    const res = await fetch(`${API_URL}/api/threads/${encodeURIComponent(threadId)}/activities/${encodeURIComponent(activityId)}/context-flow`, {
      headers: this.getHeaders(),
    })
    if (!res.ok) throw new Error(`Failed to load thread context: ${res.statusText}`)
    const { activity } = await res.json() as { activity: ThreadActivity }
    return (activity.payload ?? {}) as Record<string, unknown>
  }

  async getThreadToolDetails(threadId: string, activityId: string, signal?: AbortSignal): Promise<ThreadActivity> {
    const res = await fetch(`${API_URL}/api/threads/${encodeURIComponent(threadId)}/activities/${encodeURIComponent(activityId)}/tool-details`, {
      headers: this.getHeaders(),
      signal,
    })
    if (!res.ok) throw new Error(`Failed to load tool details: ${res.statusText}`)
    const { activity } = await res.json() as { activity: ThreadActivity }
    return activity
  }

  // ── Repositories ──────────────────────────────────────────────

  async listRepos(): Promise<AutomationRepo[]> {
    const res = await fetch(`${API_URL}/api/repos`, {
      headers: this.getHeaders(),
    })
    if (!res.ok) throw new Error(`Failed to list repos: ${res.statusText}`)
    const data = await res.json() as { repos: AutomationRepo[] }
    return data.repos
  }

  async createRepo(params: CreateRepoRequest): Promise<AutomationRepo> {
    const res = await fetch(`${API_URL}/api/repos`, {
      method: 'POST',
      headers: this.getHeaders(true),
      body: JSON.stringify(params),
    })
    if (!res.ok) throw new Error(`Failed to create repo: ${res.statusText}`)
    const data = await res.json() as { repo: AutomationRepo }
    return data.repo
  }

  async updateRepo(id: string, params: UpdateRepoRequest): Promise<AutomationRepo> {
    const res = await fetch(`${API_URL}/api/repos/${id}`, {
      method: 'PATCH',
      headers: this.getHeaders(true),
      body: JSON.stringify(params),
    })
    if (!res.ok) throw new Error(`Failed to update repo: ${res.statusText}`)
    const data = await res.json() as { repo: AutomationRepo }
    return data.repo
  }

  async deleteRepo(id: string): Promise<void> {
    const res = await fetch(`${API_URL}/api/repos/${id}`, {
      method: 'DELETE',
      headers: this.getHeaders(),
    })
    if (!res.ok) throw new Error(`Failed to delete repo: ${res.statusText}`)
  }

  // ── Repository Strategy ───────────────────────────────────────

  async getRepoStrategy(repoId: string): Promise<string> {
    const res = await fetch(`${API_URL}/api/repos/${repoId}/strategy`, {
      headers: this.getHeaders(),
    })
    if (!res.ok) throw new Error(`Failed to get strategy: ${res.statusText}`)
    const data = await res.json() as { strategy: string }
    return data.strategy
  }

  async updateRepoStrategy(repoId: string, strategy: string): Promise<string> {
    const res = await fetch(`${API_URL}/api/repos/${repoId}/strategy`, {
      method: 'PUT',
      headers: this.getHeaders(true),
      body: JSON.stringify({ strategy }),
    })
    if (!res.ok) throw new Error(`Failed to update strategy: ${res.statusText}`)
    const data = await res.json() as { strategy: string }
    return data.strategy
  }

  async generateRepoStrategy(repoId: string): Promise<string> {
    const res = await fetch(`${API_URL}/api/repos/${repoId}/strategy/generate`, {
      method: 'POST',
      headers: this.getHeaders(true),
      body: JSON.stringify({}),
    })
    if (!res.ok) {
      const err = await res.json().catch(() => ({ error: res.statusText })) as { error?: string }
      throw new Error(err.error || `Failed to generate strategy: ${res.statusText}`)
    }
    const data = await res.json() as { strategy: string }
    return data.strategy
  }

  // ── Plans ──────────────────────────────────────────────────────

  async listPlans(repoId: string): Promise<AutomationPlan[]> {
    const res = await fetch(`${API_URL}/api/repos/${repoId}/plans`, {
      headers: this.getHeaders(),
    })
    if (!res.ok) throw new Error(`Failed to list plans: ${res.statusText}`)
    const data = await res.json() as { plans: AutomationPlan[] }
    return data.plans
  }

  async createPlan(repoId: string, params?: CreatePlanRequest): Promise<AutomationPlan> {
    const res = await fetch(`${API_URL}/api/repos/${repoId}/plans`, {
      method: 'POST',
      headers: this.getHeaders(true),
      body: JSON.stringify(params ?? {}),
    })
    if (!res.ok) throw new Error(`Failed to create plan: ${res.statusText}`)
    const data = await res.json() as { plan: AutomationPlan }
    return data.plan
  }

  async getPlan(planId: string): Promise<AutomationPlan> {
    const res = await fetch(`${API_URL}/api/plans/${planId}`, {
      headers: this.getHeaders(),
    })
    if (!res.ok) throw new Error(`Failed to get plan: ${res.statusText}`)
    const data = await res.json() as { plan: AutomationPlan }
    return data.plan
  }

  async updatePlan(planId: string, params: UpdatePlanRequest): Promise<AutomationPlan> {
    const res = await fetch(`${API_URL}/api/plans/${planId}`, {
      method: 'PATCH',
      headers: this.getHeaders(true),
      body: JSON.stringify(params),
    })
    if (!res.ok) throw new Error(`Failed to update plan: ${res.statusText}`)
    const data = await res.json() as { plan: AutomationPlan }
    return data.plan
  }

  async deletePlan(planId: string): Promise<void> {
    const res = await fetch(`${API_URL}/api/plans/${planId}`, {
      method: 'DELETE',
      headers: this.getHeaders(),
    })
    if (!res.ok) throw new Error(`Failed to delete plan: ${res.statusText}`)
  }

  async generatePlanTasks(planId: string, params?: GeneratePlanTasksRequest): Promise<{ plan: AutomationPlan; generated: number }> {
    const res = await fetch(`${API_URL}/api/plans/${planId}/generate`, {
      method: 'POST',
      headers: this.getHeaders(true),
      body: JSON.stringify(params ?? {}),
    })
    if (!res.ok) {
      const err = await res.json().catch(() => ({ error: res.statusText })) as { error?: string }
      throw new Error(err.error || `Failed to generate tasks: ${res.statusText}`)
    }
    return await res.json() as { plan: AutomationPlan; generated: number }
  }

  async startPlanTask(planId: string, taskId: string): Promise<{ task: PlanTask; repo: { id: string; name: string; localPath: string; defaultBranch: string; githubUrl: string | null } }> {
    const res = await fetch(`${API_URL}/api/plans/${planId}/tasks/${taskId}/start`, {
      method: 'POST',
      headers: this.getHeaders(true),
      body: JSON.stringify({}),
    })
    if (!res.ok) throw new Error(`Failed to start task: ${res.statusText}`)
    return await res.json() as { task: PlanTask; repo: { id: string; name: string; localPath: string; defaultBranch: string; githubUrl: string | null } }
  }

  async startAllPlanTasks(planId: string): Promise<{ tasks: PlanTask[]; repo: { id: string; name: string; localPath: string; defaultBranch: string; githubUrl: string | null } }> {
    const res = await fetch(`${API_URL}/api/plans/${planId}/start`, {
      method: 'POST',
      headers: this.getHeaders(true),
      body: JSON.stringify({}),
    })
    if (!res.ok) {
      const err = await res.json().catch(() => ({ error: res.statusText })) as { error?: string }
      throw new Error(err.error || `Failed to start tasks: ${res.statusText}`)
    }
    return await res.json() as { tasks: PlanTask[]; repo: { id: string; name: string; localPath: string; defaultBranch: string; githubUrl: string | null } }
  }

  // ── Plan runs ──────────────────────────────────────────────────

  async listPlanRuns(): Promise<OrchestrationRunView[]> {
    const res = await fetch(`${API_URL}/api/plan-runs`, { headers: this.getHeaders() })
    if (!res.ok) throw new Error(await planRunErrorMessage(res, 'Failed to list runs'))
    const data = await res.json() as { runs: OrchestrationRunView[] }
    return data.runs
  }

  async getPlanRun(runId: string): Promise<OrchestrationRunView> {
    const res = await fetch(`${API_URL}/api/plan-runs/${encodeURIComponent(runId)}`, { headers: this.getHeaders() })
    if (!res.ok) throw new Error(await planRunErrorMessage(res, 'Failed to load run'))
    const data = await res.json() as { run: OrchestrationRunView }
    return data.run
  }

  async startPlanRun(planId: string, maxWorkers?: number): Promise<OrchestrationRunView> {
    const res = await fetch(`${API_URL}/api/plans/${encodeURIComponent(planId)}/runs`, {
      method: 'POST',
      headers: this.getHeaders(true),
      body: JSON.stringify(maxWorkers === undefined ? {} : { maxWorkers }),
    })
    if (!res.ok) throw new Error(await planRunErrorMessage(res, 'Failed to start run'))
    const data = await res.json() as { run: OrchestrationRunView }
    return data.run
  }

  async cancelPlanRun(runId: string): Promise<OrchestrationRunView> {
    const res = await fetch(`${API_URL}/api/plan-runs/${encodeURIComponent(runId)}/cancel`, {
      method: 'POST',
      headers: this.getHeaders(true),
      body: JSON.stringify({}),
    })
    if (!res.ok) throw new Error(await planRunErrorMessage(res, 'Failed to cancel run'))
    const data = await res.json() as { run: OrchestrationRunView }
    return data.run
  }

  async resumePlanRun(runId: string, decisions: PlanRunDecision[]): Promise<OrchestrationRunView> {
    const res = await fetch(`${API_URL}/api/plan-runs/${encodeURIComponent(runId)}/resume`, {
      method: 'POST',
      headers: this.getHeaders(true),
      body: JSON.stringify({ decisions }),
    })
    if (!res.ok) throw new Error(await planRunErrorMessage(res, 'Failed to resume run'))
    const data = await res.json() as { run: OrchestrationRunView }
    return data.run
  }

  async getPlanRunIntegration(runId: string): Promise<OrchestrationIntegrationView> {
    const res = await fetch(`${API_URL}/api/plan-runs/${encodeURIComponent(runId)}/integration`, { headers: this.getHeaders() })
    if (!res.ok) throw new Error(await planRunErrorMessage(res, 'Failed to load the review branch'))
    const data = await res.json() as { integration: OrchestrationIntegrationView }
    return data.integration
  }

  async applyPlanRun(runId: string, options: { allowPartial?: boolean; cleanup?: boolean } = {}): Promise<PlanRunApplyResult> {
    const res = await fetch(`${API_URL}/api/plan-runs/${encodeURIComponent(runId)}/apply`, {
      method: 'POST',
      headers: this.getHeaders(true),
      body: JSON.stringify(options),
    })
    if (!res.ok) throw new Error(await planRunErrorMessage(res, 'Failed to apply the review branch'))
    const data = await res.json() as { applied: PlanRunApplyResult }
    return data.applied
  }

  async cleanupPlanRun(runId: string, deleteMergedBranches = false): Promise<PlanRunCleanupResult> {
    const res = await fetch(`${API_URL}/api/plan-runs/${encodeURIComponent(runId)}/cleanup`, {
      method: 'POST',
      headers: this.getHeaders(true),
      body: JSON.stringify({ deleteMergedBranches }),
    })
    if (!res.ok) throw new Error(await planRunErrorMessage(res, 'Failed to clean up the run'))
    const data = await res.json() as { cleanup: PlanRunCleanupResult }
    return data.cleanup
  }

  async listPlanTemplates(): Promise<PlanTemplate[]> {
    const res = await fetch(`${API_URL}/api/plan-templates`, { headers: this.getHeaders() })
    if (!res.ok) throw new Error(await planRunErrorMessage(res, 'Failed to load templates'))
    const data = await res.json() as { templates: PlanTemplate[] }
    return data.templates
  }

  async instantiatePlanTemplate(templateId: string, params: Record<string, string>): Promise<{ title: string; tasks: PlanTask[] }> {
    const res = await fetch(`${API_URL}/api/plan-templates/${encodeURIComponent(templateId)}/instantiate`, {
      method: 'POST',
      headers: this.getHeaders(true),
      body: JSON.stringify({ params }),
    })
    if (!res.ok) throw new Error(await planRunErrorMessage(res, 'Failed to fill the template'))
    return await res.json() as { title: string; tasks: PlanTask[] }
  }

  async listPlanRunAttempts(runId: string, taskId: string): Promise<OrchestrationAttemptView[]> {
    const res = await fetch(
      `${API_URL}/api/plan-runs/${encodeURIComponent(runId)}/tasks/${encodeURIComponent(taskId)}/attempts`,
      { headers: this.getHeaders() },
    )
    if (!res.ok) throw new Error(await planRunErrorMessage(res, 'Failed to load attempts'))
    const data = await res.json() as { attempts: OrchestrationAttemptView[] }
    return data.attempts
  }

  async listJaitTodos(repoId: string): Promise<JaitTodo[]> {
    return (await this.listJaitTodoBoard(repoId)).todos
  }

  async listJaitTodoBoard(repoId: string): Promise<{ todos: JaitTodo[]; workActionsAvailable?: boolean }> {
    const res = await fetch(`${API_URL}/api/repos/${repoId}/todos`, {
      headers: this.getHeaders(),
    })
    if (!res.ok) throw new Error(`Failed to list todos: ${res.statusText}`)
    return res.json() as Promise<{ todos: JaitTodo[]; workActionsAvailable?: boolean }>
  }

  async transitionJaitTodoWork(todoId: string, revision: number, action: JaitTodoWorkAction): Promise<JaitTodo> {
    const res = await fetch(`${API_URL}/api/jait-todos/${encodeURIComponent(todoId)}/work`, {
      method: 'POST',
      headers: this.getHeaders(true),
      body: JSON.stringify({ ...action, revision }),
    })
    if (!res.ok) {
      const message = await planRunErrorMessage(res, 'Failed to update Todo work')
      if (res.status === 409) throw new TodoWorkConflictError(message)
      throw new Error(message)
    }
    return ((await res.json()) as { todo: JaitTodo }).todo
  }

  async startJaitTodoWork(todoId: string, revision: number): Promise<JaitTodo> {
    const res = await fetch(`${API_URL}/api/jait-todos/${encodeURIComponent(todoId)}/start`, {
      method: 'POST',
      headers: this.getHeaders(true),
      body: JSON.stringify({ revision }),
    })
    if (!res.ok) {
      const message = await planRunErrorMessage(res, 'Failed to start Todo execution')
      if (res.status === 409) throw new TodoWorkConflictError(message)
      throw new Error(message)
    }
    return ((await res.json()) as { todo: JaitTodo }).todo
  }

  async createJaitTodo(repoId: string, params: CreateJaitTodoRequest): Promise<JaitTodo> {
    const res = await fetch(`${API_URL}/api/repos/${repoId}/todos`, {
      method: 'POST',
      headers: this.getHeaders(true),
      body: JSON.stringify(params),
    })
    if (!res.ok) throw new Error(`Failed to create todo: ${res.statusText}`)
    const data = await res.json() as { todo: JaitTodo }
    return data.todo
  }

  async generateJaitTodos(repoId: string, params: GenerateJaitTodosRequest = {}): Promise<{ todos: JaitTodo[]; generated: number }> {
    const res = await fetch(`${API_URL}/api/repos/${repoId}/todos/generate`, {
      method: 'POST',
      headers: this.getHeaders(true),
      body: JSON.stringify(params),
    })
    if (!res.ok) {
      const err = await res.json().catch(() => ({})) as { error?: string }
      throw new Error(err.error || `Failed to generate todos: ${res.statusText}`)
    }
    return await res.json() as { todos: JaitTodo[]; generated: number }
  }

  async updateJaitTodo(todoId: string, params: UpdateJaitTodoRequest): Promise<JaitTodo> {
    const res = await fetch(`${API_URL}/api/jait-todos/${todoId}`, {
      method: 'PATCH',
      headers: this.getHeaders(true),
      body: JSON.stringify(params),
    })
    if (!res.ok) throw new Error(`Failed to update todo: ${res.statusText}`)
    const data = await res.json() as { todo: JaitTodo }
    return data.todo
  }

  async deleteJaitTodo(todoId: string): Promise<void> {
    const res = await fetch(`${API_URL}/api/jait-todos/${todoId}`, {
      method: 'DELETE',
      headers: this.getHeaders(),
    })
    if (!res.ok) throw new Error(`Failed to delete todo: ${res.statusText}`)
  }

  async getRemindersSnapshot(params: { status?: 'active' | 'archived' | 'all'; limit?: number } = {}, signal?: AbortSignal): Promise<ReminderSnapshot> {
    const search = new URLSearchParams()
    if (params.status) search.set('status', params.status)
    if (typeof params.limit === 'number') search.set('limit', String(params.limit))
    const query = search.toString()
    const res = await fetch(`${API_URL}/api/reminders${query ? `?${query}` : ''}`, {
      headers: this.getHeaders(),
      signal,
    })
    if (!res.ok) throw new Error(`Failed to load reminders: ${res.statusText}`)
    return res.json() as Promise<ReminderSnapshot>
  }

  async exportMemoryMarkdown(params: { status?: 'active' | 'archived' | 'all'; projectId?: string; limit?: number } = {}): Promise<string> {
    const search = new URLSearchParams()
    if (params.status) search.set('status', params.status)
    if (params.projectId && params.projectId !== 'all') search.set('projectId', params.projectId)
    if (typeof params.limit === 'number') search.set('limit', String(params.limit))
    const query = search.toString()
    const res = await fetch(`${API_URL}/api/reminders/export.md${query ? `?${query}` : ''}`, {
      headers: this.getHeaders(),
    })
    if (!res.ok) throw new Error(`Failed to export memory: ${res.statusText}`)
    return res.text()
  }

  async createReminder(params: CreateReminderRequest): Promise<ReminderRecord> {
    const res = await fetch(`${API_URL}/api/reminders`, {
      method: 'POST',
      headers: this.getHeaders(true),
      body: JSON.stringify(params),
    })
    if (!res.ok) throw new Error(`Failed to create reminder: ${res.statusText}`)
    const data = await res.json() as { reminder: ReminderRecord }
    return data.reminder
  }

  async updateReminder(id: string, params: UpdateReminderRequest): Promise<ReminderRecord> {
    const res = await fetch(`${API_URL}/api/reminders/${id}`, {
      method: 'PATCH',
      headers: this.getHeaders(true),
      body: JSON.stringify(params),
    })
    if (!res.ok) throw new Error(`Failed to update reminder: ${res.statusText}`)
    const data = await res.json() as { reminder: ReminderRecord }
    return data.reminder
  }

  async deleteReminder(id: string): Promise<void> {
    const res = await fetch(`${API_URL}/api/reminders/${id}`, {
      method: 'DELETE',
      headers: this.getHeaders(),
    })
    if (!res.ok) throw new Error(`Failed to delete reminder: ${res.statusText}`)
  }

  async listUserSecrets(params: { type?: string } = {}, signal?: AbortSignal): Promise<UserSecretRecord[]> {
    const search = new URLSearchParams()
    if (params.type) search.set('type', params.type)
    const query = search.toString()
    const res = await fetch(`${API_URL}/api/secrets${query ? `?${query}` : ''}`, {
      headers: this.getHeaders(),
      signal,
    })
    if (!res.ok) throw new Error(`Failed to load secrets: ${res.statusText}`)
    const data = await res.json() as { secrets: UserSecretRecord[] }
    return data.secrets
  }

  async createUserSecret(params: CreateUserSecretRequest): Promise<UserSecretRecord> {
    const res = await fetch(`${API_URL}/api/secrets`, {
      method: 'POST',
      headers: this.getHeaders(true),
      body: JSON.stringify(params),
    })
    if (!res.ok) throw new Error(`Failed to save secret: ${res.statusText}`)
    const data = await res.json() as { secret: UserSecretRecord }
    return data.secret
  }

  async deleteUserSecret(id: string): Promise<void> {
    const res = await fetch(`${API_URL}/api/secrets/${id}`, {
      method: 'DELETE',
      headers: this.getHeaders(),
    })
    if (!res.ok) throw new Error(`Failed to delete secret: ${res.statusText}`)
  }

  async listRepoProposals(repoId: string): Promise<RepoProposal[]> {
    return this.listJaitTodos(repoId)
  }

  async createRepoProposal(repoId: string, params: CreateRepoProposalRequest): Promise<RepoProposal> {
    return this.createJaitTodo(repoId, params)
  }

  async updateRepoProposal(proposalId: string, params: UpdateRepoProposalRequest): Promise<RepoProposal> {
    return this.updateJaitTodo(proposalId, params)
  }

  async deleteRepoProposal(proposalId: string): Promise<void> {
    return this.deleteJaitTodo(proposalId)
  }
}

export const agentsApi = new AgentsApi()
