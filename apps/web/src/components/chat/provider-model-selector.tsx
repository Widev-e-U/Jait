import { subscribeGatewayRefresh } from '@/lib/gateway-events'
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type ComponentType, type CSSProperties, type ReactNode } from 'react'
import { Check, AlertTriangle, Server, Loader2, Monitor, Search, LogIn, Copy, ExternalLink, X, Network, Brain, Star, ChevronDown, Download, Zap, Gauge, Sparkles, Rocket, Clock } from 'lucide-react'
import { toast } from 'sonner'
import { ProviderActionsMenu } from './provider-actions-menu'
import { useVirtualizer } from '@tanstack/react-virtual'
import {
  providerBrandIcon,
  providerIcon,
  providerIconUrl,
} from '@/components/icons/provider-icons'
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover'
import { Button } from '@/components/ui/button'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import { Dialog, DialogClose, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from '@/components/ui/dialog'
import { cn } from '@/lib/utils'
import { agentsApi, type ProviderId } from '@/lib/agents-api'
import { copyTextToClipboard } from '@/lib/clipboard'
import type { RepositoryRuntimeInfo } from '@/lib/automation-repositories'
import { decodeJaitModelId, formatProviderLabel, providerTypeFromId } from '@jait/shared'
import { useIsMobile } from '@/hooks/useIsMobile'
import { useAuth, type JaitBackend, type ReasoningEffort } from '@/hooks/useAuth'
import type { SessionReasoningEffort } from '@/lib/session-chat-selection'
import { useProviders } from '@/hooks/useProviders'
import { JaitIcon, formatModelDisplayLabel } from '@/components/icons/model-icons'
import { resolveActiveModel, resolveReasoningEffortOptions, effortSupportedByModel } from '@/lib/reasoning-effort-options'
import { GATEWAY_NODE_ID, resolveScopedProviderSelection, scopeProviders } from '@/lib/provider-scope'
import {
  readProjectReasoningEffortSelection,
  saveProjectReasoningEffortSelection,
} from '@/lib/project-model-cache'
import { TooltipHint } from '@/components/ui/tooltip'
import { LoadingIndicator, LoadingState } from '@/components/ui/loading-state'
import {
  loadModelFavorites,
  normalizeModelFavorites,
  normalizeModelRecents,
  pushModelRecent,
  saveModelFavorites,
  selectRecentModels,
  toggleModelFavorite,
  type ModelFavorite,
  type ModelRecent,
} from './model-favorites'
import { ProviderLoginDialog, type ProviderLoginDialogState } from '@/components/terminal/provider-login-dialog'
import { ModelPickerRail, type ModelPickerRailSection } from './model-picker-rail'

interface ModelDef {
  id: string
  name: string
  description?: string
  isDefault?: boolean
  group?: string
  reasoningEffortSupported?: boolean
  supportedReasoningEfforts?: Array<{
    reasoningEffort: string
    description?: string
  }>
}

const EMPTY_MODELS: ModelDef[] = []

type ModelCatalogResult = {
  scope: string
  version: number
} & ({ models: ModelDef[]; error?: never } | { error: string })

function effortIcon(value: string | null | undefined) {
  switch (value) {
    case 'minimal': return Zap
    case 'low': return Gauge
    case 'medium': return Brain
    case 'high': return Sparkles
    case 'ultra': case 'xhigh': return Rocket
    default: return Brain
  }
}

function isNativeReasoningEffort(value: string): value is ReasoningEffort {
  return value === 'minimal' || value === 'low' || value === 'medium' || value === 'high'
}

interface ProviderDef {
  value: ProviderId
  label: string
  description: string
}

/**
 * Whether the open picker should visibly show "Checking providers…" while a
 * background re-probe runs. The blocking `isProviderLoading` state only covers
 * the first load (`!providersLoaded`); re-probes after that must still be
 * visible instead of silently flipping rows to "unavailable" when they land.
 */
export function isProvidersReprobingVisible(input: {
  providersLoaded: boolean
  providersLoading: boolean
  providersError: unknown
}): boolean {
  return Boolean(input.providersLoaded && input.providersLoading && !input.providersError)
}

/**
 * Whether a provider row may show its login button right now. While a probe
 * or re-probe is running the auth state is not settled yet (it can arrive as
 * unknown/null and flip to authenticated when the probe lands), so the
 * button must stay hidden and the loading indicator stands in for it —
 * otherwise logged-in providers flash a login button for a second on open.
 */
export function shouldShowProviderLoginAction(input: {
  login?: boolean
  authenticated?: boolean | null
  loading: boolean
}): boolean {
  return Boolean(input.login) && input.authenticated !== true && !input.loading
}

export function resolveProviderModelReconciliation(input: {
  provider: string
  activeScopeKey: string
  loadedScopeKey: string | null
  loading: boolean
  currentModel: string | null
  models: Array<{ id: string; isDefault?: boolean }>
}): string | null | undefined {
  if (input.provider === 'jait') return undefined
  if (input.loadedScopeKey !== input.activeScopeKey || input.loading || input.models.length === 0) return undefined
  if (input.currentModel && input.models.some((entry) => entry.id === input.currentModel)) return undefined
  return (input.models.find((entry) => entry.isDefault) ?? input.models[0])?.id ?? null
}

interface ProviderModelSelectorProps {
  provider: ProviderId
  model: string | null
  onProviderChange: (provider: ProviderId) => void
  onModelChange: (model: string | null) => void
  onOpenChange?: (open: boolean) => void
  disabled?: boolean
  /** True while the chat's persisted provider is still hydrating; locks the selector and shows a spinner. */
  loading?: boolean
  className?: string
  compact?: boolean
  triggerLabel?: string
  /** Saved agent profiles change only through explicit selections. */
  allowAuto?: boolean
  reconcileSelection?: boolean
  repoRuntime?: RepositoryRuntimeInfo | null
  onMoveToGateway?: () => void
  sessionInfo?: { isRemote: boolean; remoteNode?: { nodeName: string; platform: string } } | null
  projectNodeId?: string
  terminalChat?: boolean
  projectId?: string | null
  reasoningEffort?: SessionReasoningEffort | null
  onReasoningEffortChange?: (reasoningEffort: SessionReasoningEffort | null) => void
  /** Which side the trigger tooltip opens on. Defaults to "top". */
  tooltipSide?: 'top' | 'bottom'
  /** Show a separate effort control alongside the provider and model trigger. */
  separateEffortControl?: boolean
}

// Labels/descriptions for curated providers. Icons deliberately do not live
// here: every surface resolves them through the shared brand library in
// `provider-icons.tsx` (`providerBrandIcon`), so a glyph can never drift
// between the selector, usage modal, session rows and settings.
const PROVIDER_DEFS: ProviderDef[] = [
  { value: 'jait', label: 'Jait', description: 'Native Jait agent loop. The System Two Model handles reasoning + tools; the System One Model handles bounded decisions' },
  { value: 'codex', label: 'Codex', description: 'OpenAI Codex CLI — coding agent with MCP tools' },
  { value: 'claude-code', label: 'Claude Code', description: 'Anthropic Claude Code CLI — coding agent with MCP tools' },
  { value: 'muse', label: 'Muse Code', description: 'Meta Muse Code via Agent Client Protocol' },
  { value: 'cursor', label: 'Cursor', description: 'Cursor agent via Agent Client Protocol' },
  { value: 'github-copilot-cli', label: 'GitHub Copilot CLI', description: 'GitHub Copilot CLI agent via Agent Client Protocol' },
  { value: 'pi', label: 'Pi', description: 'Pi coding agent via Agent Client Protocol' },
  { value: 'pi-gemini', label: 'Pi Gemini', description: 'Gemini-backed Pi ACP provider' },
  { value: 'deepagents', label: 'DeepAgents', description: 'DeepAgents multi-agent framework via Agent Client Protocol' },
]

export const PROVIDER_DEF_BY_ID = new Map(PROVIDER_DEFS.map((item) => [item.value, item]))

/**
 * Brand icon for a provider, or null when the provider has no known logo.
 * Resolves exclusively through the shared brand library, trying the provider
 * type, the type stripped from the (possibly account) id, then the raw id —
 * so curated providers and dynamic ACP agents (e.g. `github-copilot-cli`)
 * share the one mapping with every other surface.
 */
export function providerBrandIconOrNull(providerType: string | undefined, id: string): ComponentType<{ className?: string }> | null {
  // Account ids carry the type plus a uuid suffix (`muse-code-<uuid>`);
  // retry with the stripped type so token-anchored brand matchers hit
  // regardless of which form the caller resolved.
  const typeFromId = providerTypeFromId(id)
  return providerBrandIcon(providerType)
    ?? providerBrandIcon(typeFromId)
    ?? providerBrandIcon(id)
    ?? null
}

export function providerIconFor(providerType: string | undefined, id: string): ComponentType<{ className?: string }> {
  return providerBrandIconOrNull(providerType, id) ?? Network
}

/**
 * Remote logo (e.g. an ACP registry SVG) to use when a provider has no brand
 * icon. Registry SVGs paint with `currentColor`, which an `<img>` cannot
 * resolve — they render as solid black and vanish in dark mode. So a remote
 * logo is only used as a last resort, and is drawn as a CSS mask (see
 * `RemoteProviderLogo`) so it follows the surrounding text colour.
 */
export function providerRemoteIconUrl(providerType: string | undefined, id: string, icon: unknown): string | undefined {
  if (providerBrandIconOrNull(providerType, id)) return undefined
  return providerIconUrl(icon)
}

/**
 * Draws a remote provider logo as a themed mask: the SVG is used as a
 * `mask-image` over a `currentColor` background, so monochrome registry logos
 * stay legible in both light and dark mode instead of always rendering black.
 */
export function RemoteProviderLogo({ url, className }: { url: string; className?: string }) {
  return (
    <span
      aria-hidden="true"
      data-provider-logo="remote"
      className={cn('inline-block shrink-0 bg-current', className)}
      style={{
        maskImage: `url("${url}")`,
        WebkitMaskImage: `url("${url}")`,
        maskRepeat: 'no-repeat',
        WebkitMaskRepeat: 'no-repeat',
        maskPosition: 'center',
        WebkitMaskPosition: 'center',
        maskSize: 'contain',
        WebkitMaskSize: 'contain',
      }}
    />
  )
}

export function providerLabelFor(providerType: string | undefined, id: string): string {
  return PROVIDER_DEF_BY_ID.get(providerType ?? id)?.label
    ?? PROVIDER_DEF_BY_ID.get(providerTypeFromId(id))?.label
    ?? formatProviderLabel(providerType ?? id)
}

// Row shapes for the flat, virtualized model list: an optional favorites
// header + rows, an optional recents header + rows, then a labeled section per
// provider instance. Keeping the list flat lets @tanstack/react-virtual render
// thousands of models cheaply.
type ModelListRow =
  | {
      type: 'header'
      key: string
      label: string
      sectionIndex: number
      icon: ComponentType<{ className?: string }>
      modelCount: number
      collapsed: boolean
    }
  | {
      type: 'model'
      key: string
      model: ModelDef
      instance: { label: string; icon: ComponentType<{ className?: string }>; iconUrl?: string }
      providerId: ProviderId
      sectionIndex: number
    }

// Array.prototype.findLastIndex is ES2023 and the tsconfig lib is ES2020,
// so section navigation uses this small backscan helper instead.
function lastIndexWhere<T>(rows: readonly T[], predicate: (row: T) => boolean): number {
  for (let index = rows.length - 1; index >= 0; index -= 1) {
    if (predicate(rows[index]!)) return index
  }
  return -1
}

export const PROVIDER_SELECTOR_POPOVER_STYLE: CSSProperties = {
  height: 'min(32rem, var(--radix-popover-content-available-height, 80dvh))',
  maxHeight: 'min(32rem, var(--radix-popover-content-available-height, 80dvh))',
}

export interface InitialModelScroll {
  target: number
  align: 'start' | 'center'
}

// The list needs a measured scroll element (and a row tall enough to scroll
// through) before `scrollToIndex` can move it. Retrying ~24 frames covers a
// cold popover mount without risking a visible jump later on.
const MAX_INITIAL_SCROLL_ATTEMPTS = 24

// Where the open selector scrolls on its first frame: the selected model's
// Favorites row wins over the copy further down in its provider group. An
// unfavorited (or not-yet-favorited) selection falls back to that group row.
export function resolveInitialModelScroll(
  favoriteIndex: number,
  groupedIndex: number,
): InitialModelScroll | null {
  if (favoriteIndex >= 0) {
    // One row higher, so the `Favorites` header stays visible above the row.
    return { target: Math.max(favoriteIndex - 1, 0), align: 'start' }
  }
  if (groupedIndex >= 0) return { target: groupedIndex, align: 'center' }
  return null
}

// Backend groups surfaced by the Jait provider. The group label is the display
// name of the backend instance (e.g. "Büro · Ollama"); the backend key is the
// canonical JaitBackend used to filter and to auto-switch jait_backend.
const GROUP_TO_BACKEND: Record<string, JaitBackend> = {
  OpenAI: 'openai',
  OpenRouter: 'openrouter',
  Ollama: 'ollama',
  'Ollama Cloud': 'ollama',
  OmniRoute: 'omniroute',
}

// The group label is the backend instance the model belongs to — for named
// instances it is "<instance name> · <backend>" (e.g. "Büro · Ollama"), for
// legacy single-backend setups just the backend name ("Ollama"). Filtering by
// this label (instead of the bare backend key) keeps every instance visible as
// its own chip, so "Ollama Büro" no longer collapses into a generic "Ollama".
function modelGroupLabel(model: ModelDef): string {
  return model.group || 'Other'
}

// Group headers carry the icon of the backend provider the group belongs to.
// Labels are either the bare backend name ("Ollama") or
// "<instance name> · <backend>" (e.g. "LOCAL OmniRoute · OmniRoute"); try the
// whole label first (right matchers anchor on word boundaries), then the last
// "·"-separated segment, and fall back to the generic network glyph.
function modelGroupIcon(label: string): ComponentType<{ className?: string }> {
  return providerBrandIcon(label)
    ?? providerBrandIcon(label.split('·').pop()?.trim() ?? label)
    ?? providerIcon(null)
}

function summariseReason(reason: string): string {
  const lower = reason.toLowerCase()
  if (lower.includes('not installed') || lower.includes('not found')) return 'not installed'
  if (lower.includes('not authenticated') || lower.includes('login')) return 'not authenticated'
  return 'unavailable'
}

function isLoginStateModelError(message: string): boolean {
  const lower = message.trim().toLowerCase()
  if (!lower) return false
  if (
    lower.includes('quota')
    || lower.includes('rate limit')
    || lower.includes('token limit')
    || lower.includes('usage limit')
    || lower.includes('limit reached')
  ) {
    return false
  }
  return lower === 'authentication required'
    || lower === 'not authenticated'
    || lower.includes('not logged in')
    || lower.includes('login required')
    || lower.includes('credentials are not configured')
    || lower.includes('missing credentials')
    || lower.includes('no credentials')
}

function blurActiveElement(): void {
  if (typeof document === 'undefined') return
  const activeElement = document.activeElement
  if (activeElement instanceof HTMLElement) {
    activeElement.blur()
  }
}

export function ProviderModelSelector({
  provider,
  model,
  onProviderChange,
  onModelChange,
  onOpenChange,
  disabled,
  loading = false,
  className,
  compact = false,
  triggerLabel,
  allowAuto = false,
  reconcileSelection = true,
  repoRuntime,
  onMoveToGateway,
  sessionInfo,
  projectNodeId,
  terminalChat,
  projectId,
  reasoningEffort: controlledReasoningEffort,
  onReasoningEffortChange,
  tooltipSide = 'top',
  separateEffortControl = false,
}: ProviderModelSelectorProps) {
  const isMobile = useIsMobile()
  const { updateSettings, settings } = useAuth()
  const auto = allowAuto && provider === 'auto'
  const keys = settings?.api_keys
  const hasRouter = Boolean(keys?.SYSTEM_ONE_BASE_URL || keys?.SYSTEM_ONE_API_KEY || keys?.JEV_API_KEY)
  const reasoningEffort = controlledReasoningEffort !== undefined
    ? controlledReasoningEffort
    : settings?.reasoning_effort ?? null
  const [open, setOpen] = useState(false)
  // Held from the moment the picker opens until the on-open re-probe settles.
  // `providersLoading` only turns true after the open effect fires, which is
  // after the first paint — gating on it alone still flashes login buttons
  // for one frame (long enough to see) before they disappear.
  const [loginActionsHeld, setLoginActionsHeld] = useState(false)
  useLayoutEffect(() => {
    onOpenChange?.(open)
  }, [open, onOpenChange])
  const [search, setSearch] = useState('')
  const {
    providers: allProviders,
    remoteProviders,
    loaded: providersLoaded,
    loading: providersLoading,
    error: providersError,
    refresh: refreshProviders,
  } = useProviders()
  // Blocking load (trigger spin only) happens before the first response; after
  // that, a background re-probe must still be visible inside the open picker
  // instead of silently flipping providers to "unavailable" when it lands.
  const isProviderLoading = Boolean(loading || (!providersLoaded && providersLoading && !providersError))
  const isProvidersReprobing = isProvidersReprobingVisible({ providersLoaded, providersLoading, providersError })
  const [modelReloadVersion, setModelReloadVersion] = useState(0)
  const [providerActionBusy, setProviderActionBusy] = useState<{ provider: ProviderId; action: 'refresh' | 'logout' | 'update' } | null>(null)
  const providerActionRef = useRef(false)
  const [modelCatalog, setModelCatalog] = useState<ModelCatalogResult | null>(null)
  const [currentBackend, setCurrentBackend] = useState<string | null>(null)
  const [favorites, setFavorites] = useState<ModelFavorite[]>([])
  const [recents, setRecents] = useState<ModelRecent[]>([])
  // Collapsed group sections, by row key (`favorites` / `recent` / `section:<key>`).
  // Session-scoped: reopening the picker keeps every group visible, so models
  // can never be "lost" behind a forgotten collapsed state. Searching always
  // expands all groups (see modelRows).
  const [collapsedSections, setCollapsedSections] = useState<Set<string>>(() => new Set())
  const toggleSectionCollapsed = useCallback((key: string) => {
    setCollapsedSections((current) => {
      const next = new Set(current)
      if (!next.delete(key)) next.add(key)
      return next
    })
  }, [])
  const [authBusyProvider, setAuthBusyProvider] = useState<ProviderId | null>(null)
  const [terminalLogin, setTerminalLogin] = useState<ProviderLoginDialogState | null>(null)
  const [loginDialog, setLoginDialog] = useState<{
    providerId: ProviderId
    label: string
    tone: 'loading' | 'success' | 'error'
    message: string
    userCode?: string
    verificationUri?: string
    copied?: boolean
    waitingForCompletion?: boolean
    requiresCodeInput?: boolean
    inputPrompt?: string
  } | null>(null)
  const codeInputRef = useRef<HTMLInputElement>(null)
  const inputRef = useRef<HTMLInputElement>(null)

  useEffect(() => {
    if (isProviderLoading) setOpen(false)
  }, [isProviderLoading])

  // Re-probe when the selector is opened so auth changes made outside the app
  // (a Claude Code / Codex CLI login, a device coming online) show up the
  // moment the user looks at the list. The store throttles forced probes.
  useEffect(() => {
    if (!open || isProviderLoading) return
    let cancelled = false
    void refreshProviders({ fresh: true }).finally(() => {
      if (!cancelled) setLoginActionsHeld(false)
    })
    return () => { cancelled = true }
  }, [open, isProviderLoading, refreshProviders])

  const copyCode = async (providerId: ProviderId, code: string) => {
    const copied = await copyTextToClipboard(code)
    setLoginDialog((prev) => prev && prev.providerId === providerId ? { ...prev, copied } : prev)
  }

  const sendCode = async (providerId: ProviderId) => {
    const code = codeInputRef.current?.value.trim()
    if (!code || authBusyProvider) return
    setAuthBusyProvider(providerId)
    try {
      await agentsApi.sendProviderLoginInput(providerId, code)
      if (codeInputRef.current) codeInputRef.current.value = ''
      setLoginDialog((prev) => prev && prev.providerId === providerId
        ? { ...prev, requiresCodeInput: false, message: 'Code sent. Completing login…' }
        : prev)
      refreshProviders({ fresh: true, force: true })
    } catch (error) {
      setLoginDialog((prev) => prev && prev.providerId === providerId
        ? { ...prev, tone: 'error', message: error instanceof Error ? error.message : 'Failed to send code.' }
        : prev)
    } finally {
      setAuthBusyProvider(null)
    }
  }

  const startLogin = async (providerId: ProviderId, label: string) => {
    if (authBusyProvider) return
    setOpen(false)
    setAuthBusyProvider(providerId)
    setLoginDialog({
      providerId,
      label,
      tone: 'loading',
      message: `Starting ${label} login...`,
    })
    try {
      const result = await agentsApi.startProviderLogin(providerId)
      if (result.terminalId) {
        setLoginDialog(null)
        setTerminalLogin({ providerId, label, terminalId: result.terminalId })
        return
      }
      const copied = result.userCode
        ? await copyTextToClipboard(result.userCode)
        : false
      if (result.verificationUri) {
        window.open(result.verificationUri, '_blank', 'noopener,noreferrer')
      }
      setLoginDialog({
        providerId,
        label,
        tone: 'success',
        message: result.userCode
          ? `Device code ${copied ? 'copied to clipboard.' : 'is ready to copy.'}`
          : result.requiresCodeInput
            ? (result.inputPrompt ?? `Enter the authorization code from your browser to complete ${label} login.`)
            : result.message,
        userCode: result.userCode,
        verificationUri: result.verificationUri,
        copied,
        waitingForCompletion: true,
        requiresCodeInput: result.requiresCodeInput,
        inputPrompt: result.inputPrompt,
      })
      refreshProviders({ fresh: true, force: true })
    } catch (error) {
      setLoginDialog({
        providerId,
        label,
        tone: 'error',
        message: error instanceof Error ? error.message : `Failed to start ${label} login.`,
      })
    } finally {
      setAuthBusyProvider(null)
    }
  }

  useEffect(() => {
    if (!loginDialog || loginDialog.tone !== 'success') return

    let stopped = false
    let closeTimer: ReturnType<typeof window.setTimeout> | null = null

    async function checkAuthStatus() {
      if (stopped || !loginDialog) return
      try {
        const authStatus = await agentsApi.getProviderAuthStatus(loginDialog.providerId)
        if (stopped) return
        const loginError = authStatus.loginError
        if (loginError) {
          stopped = true
          setLoginDialog((previous) => previous && previous.providerId === loginDialog.providerId
            ? { providerId: previous.providerId, label: previous.label, tone: 'error', message: loginError }
            : previous)
          return
        }
        if (authStatus.authenticated !== true) return

        stopped = true
        refreshProviders({ fresh: true, force: true })
        setLoginDialog((prev) => prev && prev.providerId === loginDialog.providerId
          ? { ...prev, waitingForCompletion: false, message: `${loginDialog.label} is logged in.` }
          : prev)
        closeTimer = window.setTimeout(() => {
          setLoginDialog((prev) => prev && prev.providerId === loginDialog.providerId ? null : prev)
        }, 900)
      } catch {
        // Keep the login dialog open; retry on the next gateway event.
      }
    }

    const unsubscribe = subscribeGatewayRefresh(['provider.auth.changed'], checkAuthStatus, ({ payload }) =>
      (payload as { providerId?: string } | undefined)?.providerId === loginDialog.providerId)
    void checkAuthStatus()

    return () => {
      unsubscribe()
      stopped = true
      if (closeTimer) window.clearTimeout(closeTimer)
    }
  }, [loginDialog?.providerId, loginDialog?.tone, loginDialog?.label, refreshProviders])

  useEffect(() => {
    if (!open) return
    setSearch('')
  }, [open])

  // ── Provider scope ─────────────────────────────────────────────────
  // A project pinned to a device scopes the picker to that device; on the
  // gateway every provider is listed, each labelled with the device it runs on.
  const scopeNodeId = (projectNodeId?.trim() || repoRuntime?.nodeId || GATEWAY_NODE_ID)
  const connectedNodeIds = useMemo(() => remoteProviders.map((node) => node.nodeId), [remoteProviders])

  const { entries: scopedEntries, scopeNodeOffline, scopeNodeLabel } = useMemo(() => scopeProviders({
    providers: terminalChat ? allProviders.filter((entry) => entry.id === 'jait') : allProviders,
    scopeNodeId,
    connectedNodeIds: terminalChat ? [scopeNodeId] : connectedNodeIds,
    availableProviderIds: terminalChat ? [] : repoRuntime?.availableProviders,
    scopeNodeLabel: repoRuntime?.locationLabel,
    loading: !providersLoaded || Boolean(repoRuntime?.loading),
  }), [terminalChat, allProviders, connectedNodeIds, providersLoaded, repoRuntime?.availableProviders, repoRuntime?.loading, repoRuntime?.locationLabel, scopeNodeId])

  const providerEntries = useMemo(() => scopedEntries.map((entry) => ({
    value: entry.id,
    label: entry.name || entry.id,
    icon: providerIconFor(entry.providerType, entry.id),
    iconUrl: providerRemoteIconUrl(entry.providerType, entry.id, entry.icon),
    description: entry.description,
    isAvailable: entry.isAvailable,
    reason: entry.reason,
    nodeId: entry.nodeId,
    nodeLabel: entry.nodeName,
    auth: entry.auth,
    update: entry.update,
  })), [scopedEntries])

  const runProviderAction = async (entry: typeof providerEntries[number], action: 'refresh' | 'logout' | 'update') => {
    if (providerActionRef.current || authBusyProvider) return
    providerActionRef.current = true
    setProviderActionBusy({ provider: entry.value, action })
    const updateToastId = action === 'update'
      ? toast.loading(`Installing ${entry.label} CLI ${entry.update?.latestVersion ?? 'update'}…`)
      : undefined
    try {
      if (action === 'refresh') {
        await agentsApi.refreshProviderModels(entry.value, entry.nodeId)
        setModelReloadVersion((version) => version + 1)
        toast.success(`${entry.label} models refreshed.`)
      } else if (action === 'update') {
        const result = await agentsApi.updateProvider(entry.value)
        await refreshProviders({ fresh: true, force: true })
        setModelReloadVersion((version) => version + 1)
        toast.success(result.message || `${entry.label} updated.`, { id: updateToastId })
      } else {
        const result = await agentsApi.logoutProvider(entry.value)
        agentsApi.resetProviderModels()
        await refreshProviders({ fresh: true, force: true })
        setModelReloadVersion((version) => version + 1)
        toast.success(result.message || `${entry.label} logged out.`)
      }
    } catch (error) {
      const verb = action === 'refresh' ? 'refresh models' : action === 'update' ? 'update' : 'log out'
      toast.error(error instanceof Error ? error.message : `Failed to ${verb} for ${entry.label}.`, { id: updateToastId })
    } finally {
      providerActionRef.current = false
      setProviderActionBusy(null)
    }
  }

  // Models come from the device that hosts the selected provider — never from
  // the project's device, which may be a different machine entirely.
  const activeEntry = providerEntries.find((entry) => entry.value === provider)
  const activeProviderNodeId = activeEntry?.nodeId
  // Re-fetch once the active provider becomes authenticated (e.g. right after a
  // CLI login): the earlier fetch failed with an auth error and nothing else
  // would re-trigger it, leaving the panel stuck on "not logged in".
  const activeProviderAuthenticated = activeEntry?.auth?.authenticated === true
  const providerScopeResolved = providersLoaded || Boolean(providersError)
  const activeModelScopeKey = `${provider}:${activeProviderNodeId ?? ''}`

  const catalogScope = `${activeModelScopeKey}:${activeProviderAuthenticated}`
  const catalogForScope = modelCatalog?.scope === catalogScope ? modelCatalog : null
  const catalog = catalogForScope?.version === modelReloadVersion ? catalogForScope : null
  const loadingModels = !auto && providerScopeResolved && !isProviderLoading && !catalog
  const models = catalog && 'models' in catalog ? catalog.models : EMPTY_MODELS
  const loadedModelScopeKey = catalog && 'models' in catalog ? activeModelScopeKey : null
  const modelError = catalogForScope?.error ?? null

  useEffect(() => {
    if (auto || !providerScopeResolved || isProviderLoading) return
    let cancelled = false
    const request = { scope: catalogScope, version: modelReloadVersion }
    agentsApi.listProviderModels(provider, activeProviderNodeId).then(
      (result) => {
        if (cancelled) return
        setModelCatalog({ ...request, models: result.models })
        if (result.currentBackend) setCurrentBackend(result.currentBackend)
      },
      (error: unknown) => {
        if (!cancelled) setModelCatalog({ ...request, error: error instanceof Error ? error.message : 'Failed to load models' })
      },
    )
    return () => { cancelled = true }
  }, [auto, catalogScope, provider, activeProviderNodeId, providerScopeResolved, isProviderLoading, modelReloadVersion])

  useEffect(() => {
    // A terminal can intentionally clear the model or use a fully qualified
    // model ID that is absent from a partial browser catalog.
    if (terminalChat || !reconcileSelection || isProviderLoading) return
    const nextModel = resolveProviderModelReconciliation({
      provider,
      activeScopeKey: activeModelScopeKey,
      loadedScopeKey: loadedModelScopeKey,
      loading: loadingModels,
      currentModel: model,
      models,
    })
    if (nextModel !== undefined && nextModel !== model) onModelChange(nextModel)
  }, [terminalChat, activeModelScopeKey, loadedModelScopeKey, provider, loadingModels, model, models, onModelChange, reconcileSelection, isProviderLoading])

  // Drop a selection the current scope cannot run — e.g. the project moved to a
  // device that does not host the selected provider. Only done once the
  // provider list is known, so a slow first load never resets the choice.
  //
  // `providersLoaded` latches true after the shared store's *first* response
  // and never resets (provider-store.ts) — including the very first page-load
  // probe, which can be a stale gateway-side snapshot (e.g. an account that
  // hadn't finished authenticating yet). Acting on that immediately would
  // silently switch the user's provider on every reload/project-switch that
  // happens to land on a stale snapshot. So the first time an entry looks
  // unavailable, request a fresh re-probe and wait for it to confirm before
  // actually switching anything.
  const unavailableSinceRef = useRef<string | null>(null)
  useEffect(() => {
    if (!providersLoaded || isProviderLoading) return
    if (repoRuntime?.loading) return
    if (!reconcileSelection || auto) return
    const entry = providerEntries.find((item) => item.value === provider)
    // Merely signed out is not a reason to switch: on the gateway the entry
    // stays selected so the user can log in from right here. A provider this
    // scope cannot reach at all (wrong device, offline device) is replaced.
    if (entry && (entry.isAvailable || scopeNodeId === GATEWAY_NODE_ID)) {
      unavailableSinceRef.current = null
      return
    }
    const key = `${provider}:${scopeNodeId}`
    if (unavailableSinceRef.current !== key) {
      unavailableSinceRef.current = key
      void refreshProviders({ fresh: true })
      return
    }
    const nextProvider = resolveScopedProviderSelection(provider, providerEntries)
    if (nextProvider !== provider) {
      onProviderChange(nextProvider)
    }
  }, [auto, onProviderChange, provider, providerEntries, providersLoaded, isProviderLoading, refreshProviders, repoRuntime?.loading, scopeNodeId, reconcileSelection])

  const currentProvider = auto
    ? { ...providerEntries[0]!, value: 'auto', label: 'Auto', icon: JaitIcon, iconUrl: undefined, auth: undefined }
    : providerEntries.find((item) => item.value === provider) ?? providerEntries[0]!
  const CurrentIcon = currentProvider.icon
  const currentModel = model ? models.find((entry) => entry.id === model) : null
  const displayModelLabel = auto ? 'Per task' : currentModel?.name || model
    ? formatModelDisplayLabel(currentModel?.name ?? model!)
    : 'Default'
  const locationLabel = currentProvider.nodeLabel
    ?? scopeNodeLabel
    ?? (sessionInfo?.isRemote ? sessionInfo.remoteNode?.nodeName : undefined)
  const showMoveToGateway = Boolean(onMoveToGateway) && scopeNodeOffline

  const searchLower = search.trim().toLowerCase()
  const filteredModels = useMemo(() => {
    if (!searchLower) return models
    return models.filter((entry) =>
      entry.id.toLowerCase().includes(searchLower)
      || entry.name.toLowerCase().includes(searchLower)
      || entry.description?.toLowerCase().includes(searchLower),
    )
  }, [models, searchLower])

  // Favorites are scoped to the active provider and surface as their own
  // always-on-top section (T3-style), so the models you actually use never
  // depend on scrolling position or search state.
  const favoriteModels = useMemo(() => {
    if (searchLower) return []
    const modelMap = new Map(models.map((entry) => [entry.id, entry]))
    const seen = new Set<string>()
    const out: ModelDef[] = []
    for (const favorite of favorites) {
      if (favorite.provider !== provider) continue
      const entry = modelMap.get(favorite.modelId)
      if (!entry || seen.has(entry.id)) continue
      seen.add(entry.id)
      out.push(entry)
    }
    return out
  }, [favorites, provider, models, searchLower])

  // Recents mirror favorites: newest picks for the active provider, minus
  // anything already pinned under Favorites so the sections never overlap.
  const recentModels = useMemo(() => {
    if (searchLower) return []
    const modelMap = new Map(models.map((entry) => [entry.id, entry]))
    return selectRecentModels(recents, favorites, provider, modelMap)
  }, [recents, favorites, provider, models, searchLower])

  // Sections: for jait, one section per backend group (so the whole model
  // catalog is reachable without the old backend filter chips); for CLI/API
  // providers, a single section labelled with the active provider instance.
  const instanceSections = useMemo(() => {
    if (provider !== 'jait') {
      return filteredModels.length > 0
        ? [{ key: 'default', label: currentProvider.label, models: filteredModels, instance: currentProvider }]
        : []
    }
    const byKey = new Map<string, { key: string; label: string; models: ModelDef[]; instance: typeof currentProvider }>()
    for (const entry of filteredModels) {
      const label = modelGroupLabel(entry)
      const key = label.toLowerCase()
      let section = byKey.get(key)
      if (!section) {
        section = { key, label, models: [], instance: currentProvider }
        byKey.set(key, section)
      }
      section.models.push(entry)
    }
    return Array.from(byKey.entries())
      .sort((a, b) => a[0].localeCompare(b[0]))
      .map(([, section]) => section)
  }, [filteredModels, provider, currentProvider])

  // Flat row list for the virtualizer: optional favorites block, optional
  // recent block, then one labelled section per provider instance.
  const modelRows = useMemo<ModelListRow[]>(() => {
    const rows: ModelListRow[] = []
    // Searching always shows every match: a collapsed group must never hide
    // the model the user is actively looking for.
    const isCollapsed = (key: string) => !searchLower && collapsedSections.has(key)
    let sectionIndex = 0
    if (favoriteModels.length > 0) {
      const collapsed = isCollapsed('favorites')
      rows.push({ type: 'header', key: 'favorites', label: 'Favorites', sectionIndex, icon: Star, modelCount: favoriteModels.length, collapsed })
      if (!collapsed) {
        for (const entry of favoriteModels) {
          rows.push({ type: 'model', key: `fav:${provider}:${entry.id}`, model: entry, instance: currentProvider, providerId: provider, sectionIndex })
        }
      }
      sectionIndex += 1
    }
    if (recentModels.length > 0) {
      const collapsed = isCollapsed('recent')
      rows.push({ type: 'header', key: 'recent', label: 'Recent', sectionIndex, icon: Clock, modelCount: recentModels.length, collapsed })
      if (!collapsed) {
        for (const entry of recentModels) {
          rows.push({ type: 'model', key: `recent:${provider}:${entry.id}`, model: entry, instance: currentProvider, providerId: provider, sectionIndex })
        }
      }
      sectionIndex += 1
    }
    for (const section of instanceSections) {
      const collapsed = isCollapsed(`section:${section.key}`)
      rows.push({ type: 'header', key: `section:${section.key}`, label: section.label, sectionIndex, icon: modelGroupIcon(section.label), modelCount: section.models.length, collapsed })
      if (!collapsed) {
        for (const entry of section.models) {
          rows.push({ type: 'model', key: `${provider}:${section.key}:${entry.id}`, model: entry, instance: section.instance, providerId: provider, sectionIndex })
        }
      }
      sectionIndex += 1
    }
    return rows
  }, [favoriteModels, recentModels, instanceSections, provider, currentProvider, collapsedSections, searchLower])

  // Rail sections (desktop only): one entry per top-level section so you can
  // click straight to a provider group without scrolling a long catalog.
  // `startIndex` is the absolute row index of the section header in the
  // flattened `modelRows` list, so the rail can scroll the virtualizer there.
  const railSections = useMemo<ModelPickerRailSection[]>(() => {
    const sections: ModelPickerRailSection[] = []
    const startIndexFor = (key: string) => {
      const index = modelRows.findIndex((row) => row.type === 'header' && row.key === key)
      return index >= 0 ? index : 0
    }
    if (favoriteModels.length > 0) {
      sections.push({ key: 'favorites', startIndex: startIndexFor('favorites'), label: 'Favorites', kind: 'favorites' })
    }
    if (recentModels.length > 0) {
      sections.push({ key: 'recent', startIndex: startIndexFor('recent'), label: 'Recent', kind: 'recent' })
    }
    for (const section of instanceSections) {
      sections.push({ key: section.key, startIndex: startIndexFor(`section:${section.key}`), label: section.label, kind: 'instance' })
    }
    return sections
  }, [favoriteModels, recentModels, instanceSections, modelRows])

  const modelListRef = useRef<HTMLDivElement | null>(null)
  // The popover mounts its portal after opening; notify the virtualizer when
  // the scroll element appears instead of waiting for another state update.
  const [modelListElement, setModelListElement] = useState<HTMLDivElement | null>(null)
  const attachModelList = useCallback((element: HTMLDivElement | null) => {
    modelListRef.current = element
    setModelListElement(element)
  }, [])
  // Stable per-row keys: a row's measurement must follow the row when the list
  // changes shape (favorite toggled, group collapsed, search filtered). With
  // index keys the size of e.g. the Favorites header sticks to slot 0 and every
  // later row inherits the wrong size — rows overlap and section headers paint
  // through their neighbours.
  const modelRowKey = useCallback((index: number) => modelRows[index]?.key ?? index, [modelRows])
  const modelVirtualizer = useVirtualizer({
    count: modelRows.length,
    getScrollElement: () => modelListElement,
    // Header rows have a 24px icon and equal vertical padding (44px tall). Keeping the
    // estimate at/above the real height means rows never get positioned on top of
    // a group header while measurements settle.
    estimateSize: (index) => (modelRows[index]?.type === 'header' ? 44 : 46),
    overscan: 12,
    enabled: open,
    getItemKey: modelRowKey,
  })

  // Scroll the currently selected model into view when the list opens. Never
  // call `measure()` here: it clears the whole item-size cache and rows only
  // re-measure on size *changes*, so the list would be positioned by estimates
  // (and overlap) until every row happened to resize again. Rows measure
  // themselves when they mount and when they actually change size.
  // Only scroll once per open. Later `modelRows` changes (toggling a favorite
  // with the star or the `f` key, collapsing a group, loading the catalog) must
  // not yank the list back to the selection while the user is browsing.
  //
  // The ref records *which* target the open-scroll already reached rather than a
  // plain "done" flag: the catalog and the derived Favorites block can arrive a
  // beat after the popover mounts, so the first pass may only find the provider
  // row. Remembering "grouped" allows exactly one upgrade to the Favorites row
  // once that row exists — and nothing after that.
  const initialScrollRef = useRef<'favorite' | 'grouped' | null>(null)
  // Favorites win: when the active model is pinned, the selector opens on its
  // Favorites row even though the very same model also lives further down in
  // its provider group. Only an unfavorited model scrolls to its group row.
  useEffect(() => {
    if (!open) {
      initialScrollRef.current = null
      return
    }
    if (initialScrollRef.current === 'favorite' || !model) return
    const favoriteIndex = modelRows.findIndex((row) => row.type === 'model' && row.key.startsWith('fav:') && row.model.id === model)
    // A collapsed Favorites block hides its rows; expand it so the selection is
    // actually reachable, and let the re-render below run this effect again.
    if (favoriteIndex < 0 && !searchLower && collapsedSections.has('favorites') && favoriteModels.some((entry) => entry.id === model)) {
      setCollapsedSections((current) => {
        if (!current.has('favorites')) return current
        const next = new Set(current)
        next.delete('favorites')
        return next
      })
      return
    }
    // The popover mounts this list in the same commit that flips `open`, so the
    // scroll element can still be zero-height (or the rows not yet measured)
    // when the first frame runs — `scrollToIndex` then silently does nothing.
    // Retry for a few frames instead of burning the one-shot guard on a scroll
    // that never landed, otherwise the selector opens on row 0 with a favorite
    // selected far down the list.
    let cancelled = false
    let retryTimer: ReturnType<typeof setTimeout> | undefined
    let attempts = 0
    // The virtualizer only measures rows from the top of the list down to the
    // viewport, so `scrollToIndex` bails out for a target below that window
    // (`getOffsetForIndex` finds no measurement and returns undefined). Land a
    // coarse estimated jump first, which brings the target row into the
    // measured window, then align precisely on the next pass.
    let coarseJumped = false
    const isSelectionVisible = (list: HTMLElement) => {
      const box = list.getBoundingClientRect()
      for (const row of list.querySelectorAll('[role="option"][aria-selected="true"]')) {
        const rect = row.getBoundingClientRect()
        if (rect.height > 0 && rect.bottom > box.top + 1 && rect.top < box.bottom - 1) return true
      }
      return false
    }
    const attemptScroll = () => {
      if (cancelled) return
      const favoriteRow = modelRows.findIndex((row) => row.type === 'model' && row.key.startsWith('fav:') && row.model.id === model)
      const groupedIndex = modelRows.findIndex((row) => row.type === 'model' && row.model.id === model)
      const scroll = resolveInitialModelScroll(favoriteRow, groupedIndex)
      if (!scroll) return
      const target = favoriteRow >= 0 ? 'favorite' : 'grouped'
      // Already on the best target this open can offer (or the user is browsing).
      if (initialScrollRef.current === 'favorite' || (initialScrollRef.current === 'grouped' && target === 'grouped')) return
      const list = modelListRef.current
      const scrollable = list !== null && list.scrollHeight > list.clientHeight + 1
      if (!scrollable && attempts < MAX_INITIAL_SCROLL_ATTEMPTS) {
        attempts += 1
        retryTimer = setTimeout(attemptScroll, 40)
        return
      }
      if (list && !coarseJumped && scroll.target > 0 && modelRows.length > 0) {
        // Average rendered row height: the total size covers every row, so this
        // estimate is good enough to bring the target into the measured window.
        const totalSize = modelVirtualizer.getTotalSize()
        const average = totalSize > 0 ? totalSize / modelRows.length : 0
        const estimated = scroll.align === 'center'
          ? (scroll.target + 0.5) * average - list.clientHeight / 2
          : scroll.target * average
        if (average > 0 && Math.abs(list.scrollTop - estimated) > Math.max(list.clientHeight, average)) {
          coarseJumped = true
          list.scrollTop = Math.max(estimated, 0)
          if (attempts < MAX_INITIAL_SCROLL_ATTEMPTS) {
            attempts += 1
            retryTimer = setTimeout(attemptScroll, 60)
            return
          }
        }
      }
      modelVirtualizer.scrollToIndex(scroll.target, { align: scroll.align })
      // `scrollToIndex` bails out silently while the target row is still
      // unmeasured, so trust the DOM over the call: only keep the one-shot
      // guard once the selected row is actually inside the list viewport.
      if (list && attempts < MAX_INITIAL_SCROLL_ATTEMPTS && !isSelectionVisible(list)) {
        attempts += 1
        coarseJumped = false
        retryTimer = setTimeout(attemptScroll, 80)
        return
      }
      initialScrollRef.current = target
    }
    attemptScroll()
    return () => {
      cancelled = true
      if (retryTimer !== undefined) clearTimeout(retryTimer)
    }
  }, [open, modelVirtualizer, model, modelRows, favoriteModels, collapsedSections, searchLower])

  const [highlightedIndex, setHighlightedIndex] = useState(-1)

  // When the model catalog or search changes, re-anchor the highlight on the
  // currently selected model (or the first row) so keyboard nav stays sane.
  useEffect(() => {
    if (!open || modelRows.length === 0) return
    const currentIndex = modelRows.findIndex((row) => row.type === 'model' && row.model.id === model)
    setHighlightedIndex(currentIndex >= 0 ? currentIndex : 0)
  }, [open, model, modelRows])

  // Reset the search box whenever the selector opens.
  useEffect(() => {
    if (!open) return
    setSearch('')
  }, [open])

  const moveHighlight = (start: number, delta: number) => {
    const rowCount = modelRows.length
    if (rowCount === 0) return
    const direction = delta >= 0 ? 1 : -1
    let index = start
    for (let steps = 0; steps < rowCount; steps += 1) {
      index += direction
      if (index < 0 || index >= rowCount) break
      if (modelRows[index]!.type === 'model') {
        setHighlightedIndex(index)
        modelVirtualizer.scrollToIndex(index, { align: 'auto' })
        return
      }
    }
    if (index < 0) {
      setHighlightedIndex(0)
      modelVirtualizer.scrollToIndex(0, { align: 'auto' })
    }
  }

  // Favorites and recents live in user settings (`model_favorites` /
  // `model_recents`), so a star or a pick made here shows up on every device.
  // localStorage is only a mirror for signed-out sessions and a one-time seed.
  const favoritesRef = useRef<ModelFavorite[]>([])
  const recentsRef = useRef<ModelRecent[]>([])

  const applyFavorites = useCallback((next: ModelFavorite[]) => {
    favoritesRef.current = next
    setFavorites(next)
    saveModelFavorites(next)
    updateSettings({ model_favorites: next }).catch(() => toast.error('Could not save favorites'))
  }, [updateSettings])

  const toggleFavoriteModel = useCallback((entry: ModelDef) => {
    applyFavorites(toggleModelFavorite(favoritesRef.current, provider, entry.id))
  }, [applyFavorites, provider])

  const recordRecentModel = useCallback((selectedProvider: ProviderId, modelId: string) => {
    const next = pushModelRecent(recentsRef.current, selectedProvider, modelId, Date.now())
    recentsRef.current = next
    setRecents(next)
    updateSettings({ model_recents: next }).catch(() => {})
  }, [updateSettings])

  // Hydrate from settings; a device that only has the old localStorage
  // favorites pushes them upstream once, then drops the local copy.
  const seededFavoritesRef = useRef(false)
  const pinsKey = `${JSON.stringify(settings?.model_favorites ?? [])}|${JSON.stringify(settings?.model_recents ?? [])}`
  const settingsRef = useRef(settings)
  settingsRef.current = settings
  useEffect(() => {
    const currentSettings = settingsRef.current
    if (!currentSettings) return
    const remoteFavorites = normalizeModelFavorites(currentSettings.model_favorites)
    const remoteRecents = normalizeModelRecents(currentSettings.model_recents)
    recentsRef.current = remoteRecents
    setRecents(remoteRecents)
    if (!seededFavoritesRef.current) {
      seededFavoritesRef.current = true
      const localFavorites = loadModelFavorites()
      if (remoteFavorites.length === 0 && localFavorites.length > 0) {
        favoritesRef.current = localFavorites
        setFavorites(localFavorites)
        saveModelFavorites([])
        updateSettings({ model_favorites: localFavorites }).catch(() => {})
        return
      }
    }
    favoritesRef.current = remoteFavorites
    setFavorites(remoteFavorites)
  }, [pinsKey, updateSettings])

  // Keyboard: arrows move the highlight across model rows, Home/End jump to the
  // list ends, Enter/Space select the highlighted row, Escape closes, and 'f'
  // toggles the favorite on the highlighted row (ignored while typing in the
  // search box).
  const handleModelListKeyDown = (event: KeyboardEvent) => {
    const rowCount = modelRows.length
    if (rowCount === 0) return

    const activeElement = document.activeElement
    const typingInSearch = activeElement instanceof HTMLInputElement && activeElement === inputRef.current

    if (event.key === 'f' && !typingInSearch) {
      const current = modelRows[highlightedIndex]
      if (current?.type !== 'model') return
      event.preventDefault()
      toggleFavoriteModel(current.model)
      return
    }

    if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      event.preventDefault()
      moveHighlight(highlightedIndex, event.key === 'ArrowDown' ? 1 : -1)
      return
    }
    if (event.key === 'ArrowRight' || event.key === 'ArrowLeft') {
      event.preventDefault()
      const currentSection = modelRows[highlightedIndex]?.sectionIndex
      if (currentSection === undefined) return
      const targetIndex = event.key === 'ArrowRight'
        ? modelRows.findIndex((row) => row.sectionIndex === currentSection + 1)
        : lastIndexWhere(modelRows, (row) => row.sectionIndex === currentSection - 1)
      if (targetIndex < 0) return
      setHighlightedIndex(targetIndex)
      modelVirtualizer.scrollToIndex(targetIndex, { align: 'start' })
      return
    }
    if (event.key === 'Home' || event.key === 'End') {
      event.preventDefault()
      moveHighlight(event.key === 'Home' ? -1 : rowCount, event.key === 'Home' ? -1 : 1)
      return
    }
    if (event.key === 'Enter' || event.key === ' ') {
      event.preventDefault()
      const current = modelRows[highlightedIndex]
      const target = current?.type === 'model'
        ? current
        : modelRows.find((row) => row.type === 'model')
      if (target?.type === 'model') handleModelSelect(target.model.id)
      return
    }
    if (event.key === 'Escape') {
      event.preventDefault()
      setOpen(false)
    }
  }

  // Rail jump: scroll the virtualizer to the section header row and anchor the
  // keyboard highlight there, so Enter starts at the first model of the group.
  const handleRailJump = (startIndex: number) => {
    if (modelRows.length === 0) return
    const target = Math.min(Math.max(startIndex, 0), modelRows.length - 1)
    setHighlightedIndex(target)
    modelVirtualizer.scrollToIndex(target, { align: 'start' })
  }

  const modelErrorMessage = useMemo(() => {
    if (!modelError) return null
    const providerLabel = currentProvider.label
    if (currentProvider.auth?.authenticated === false && isLoginStateModelError(modelError)) {
      return `You're not logged in to ${providerLabel}.`
    }
    return modelError
  }, [currentProvider.auth?.authenticated, currentProvider.label, modelError])

  const handleProviderSelect = (nextProvider: ProviderId) => {
    if (disabled || isProviderLoading) return
    onProviderChange(nextProvider)
  }

  useEffect(() => {
    if (controlledReasoningEffort !== undefined || provider !== 'jait') return
    const savedReasoningEffort = readProjectReasoningEffortSelection(projectId, provider)
    if (savedReasoningEffort === undefined || savedReasoningEffort === reasoningEffort) return
    const nativeEffort = savedReasoningEffort === null || isNativeReasoningEffort(savedReasoningEffort)
      ? savedReasoningEffort
      : null
    updateSettings({ reasoning_effort: nativeEffort }).catch(() => {})
  }, [controlledReasoningEffort, projectId, provider, reasoningEffort, updateSettings])

  const activeModelDef = resolveActiveModel(models, model)
  const reasoningEfforts = resolveReasoningEffortOptions(activeModelDef)
  const modelSupportsReasoning = reasoningEfforts !== null
  const reasoningLabel = reasoningEfforts
    ? (reasoningEffort == null ? 'Default' : reasoningEfforts.find((effort) => effort.value === reasoningEffort)?.label)
    : undefined

  const handleReasoningEffortChange = (next: SessionReasoningEffort | null) => {
    saveProjectReasoningEffortSelection(projectId, provider, next)
    onReasoningEffortChange?.(next)
    if (provider === 'jait') {
      const nativeEffort = next === null || isNativeReasoningEffort(next) ? next : null
      updateSettings({ reasoning_effort: nativeEffort }).catch(() => toast.error('Could not save reasoning effort'))
    }
    setOpen(false)
  }

  const handleModelSelect = (modelId: string) => {
    recordRecentModel(provider, modelId)
    // Auto-switch jaitBackend when picking a model from a different backend group
    const selectedModel = models.find((m) => m.id === modelId)
    if (provider === 'jait' && selectedModel) {
      const targetBackend = decodeJaitModelId(modelId)?.backend
        ?? (selectedModel.group ? GROUP_TO_BACKEND[selectedModel.group] : undefined)
      if (targetBackend && targetBackend !== currentBackend) {
        updateSettings({ jait_backend: targetBackend }).then(() => {
          setCurrentBackend(targetBackend)
        }).catch(() => {})
      }
    }
    const clearEffort = !effortSupportedByModel(selectedModel ?? null, reasoningEffort ?? null)
    if (clearEffort) {
      saveProjectReasoningEffortSelection(projectId, provider, null)
      onReasoningEffortChange?.(null)
    }
    // Persist the picked model so background channels (e.g. WhatsApp) reply
    // with the same model instead of falling back to the server default.
    if (provider === 'jait') {
      // Clear a leftover reasoning-effort preference when moving to a model
      // that doesn't accept it, so it isn't silently forwarded to the API.
      if (clearEffort) {
        updateSettings({ selected_model: modelId, reasoning_effort: null }).catch(() => toast.error('Could not save model selection'))
      } else {
        updateSettings({ selected_model: modelId }).catch(() => toast.error('Could not save model selection'))
      }
    }
    onModelChange(modelId)
    setOpen(false)
  }

  const handleOpenChange = useCallback((nextOpen: boolean) => {
    if (nextOpen && (disabled || isProviderLoading)) return
    if (nextOpen && isMobile) blurActiveElement()
    // Hold login buttons before the first paint, not in the open effect:
    // the effect runs after paint, by which time the buttons already flashed.
    if (nextOpen) setLoginActionsHeld(true)
    setOpen(nextOpen)
  }, [disabled, isMobile, isProviderLoading])

  const triggerButton = (
    <TooltipHint side={tooltipSide} contentClassName="provider-model-tooltip" content={<div className="space-y-1 py-0.5"><p className="font-medium">{currentProvider.label}</p><p className="break-words text-muted-foreground">{displayModelLabel}</p>{reasoningLabel && <p className="text-muted-foreground">Reasoning: {reasoningLabel}</p>}<p className="border-t pt-1 text-[10px] text-muted-foreground">Choose provider and model</p></div>}>
    <button
      type="button"
      disabled={disabled}
      onClick={isMobile ? () => handleOpenChange(true) : undefined}
      className={cn(
        'inline-flex h-10 max-w-full items-center gap-1.5 rounded-md border border-transparent px-2 py-1 text-sm font-medium text-muted-foreground sm:h-8 sm:px-1.5 sm:text-compact-label',
        'hover:text-foreground hover:bg-muted/60 transition-colors',
        'focus-visible:outline-none focus-visible:border-ring/60 focus-visible:ring-1 focus-visible:ring-inset focus-visible:ring-ring/50',
        'disabled:pointer-events-none disabled:opacity-50',
        className,
      )}
      aria-busy={loadingModels || undefined}
      aria-label={triggerLabel ?? `Provider ${currentProvider.label}, model ${displayModelLabel}${reasoningLabel && !separateEffortControl ? `, reasoning ${reasoningLabel}` : ''}`}
    >
      {compact && loadingModels
        ? <LoadingIndicator className="size-icon-md" />
        : currentProvider.iconUrl
        ? <RemoteProviderLogo url={currentProvider.iconUrl} className="size-icon-md" />
        : <CurrentIcon className="size-icon-md shrink-0" />}
      {!compact && (
        <span className="flex min-w-0 items-center gap-1.5">
          <span className="max-w-32 truncate text-foreground/90">{currentProvider.label}</span>
          <span className="h-3 w-px shrink-0 bg-border" aria-hidden="true" />
          <span className="max-w-36 translate-y-px truncate font-mono text-[11px] font-normal opacity-75">{displayModelLabel}</span>
        </span>
      )}
      {!compact && reasoningLabel && !separateEffortControl && (
        <span className="inline-flex max-w-28 shrink-0 items-center gap-1 rounded-sm bg-blue-500/10 px-1.5 py-0.5 text-[10px] font-medium leading-none text-blue-500">
          <Brain className="size-icon-xs shrink-0" aria-hidden="true" />
          <span className="truncate">{reasoningLabel}</span>
        </span>
      )}
      {!compact && loadingModels && <LoadingIndicator />}
      <ChevronDown className="size-icon-xs shrink-0 opacity-60" />
    </button>
    </TooltipHint>
  )

  const triggerWithProviderActions = (trigger: ReactNode) => activeEntry ? (
    <ProviderActionsMenu
      label={activeEntry.label}
      busy={Boolean(providerActionBusy || authBusyProvider)}
      canRefresh={activeEntry.isAvailable}
      canLogout={Boolean(activeEntry.auth?.logout) && activeEntry.auth?.authenticated !== false
        && !(scopeNodeOffline && activeEntry.nodeId !== GATEWAY_NODE_ID)}
      onRefresh={() => { void runProviderAction(activeEntry, 'refresh') }}
      onLogout={() => { void runProviderAction(activeEntry, 'logout') }}
    >
      {trigger}
    </ProviderActionsMenu>
  ) : trigger

  const selectorContent = (
    // Split layout: on phones both panes share the width 50/50 (provider names
    // stay readable and the model list keeps a full column). From tablet up the
    // provider pane is only as wide as its own content — it never truncates a
    // provider name — and the model pane absorbs every extra pixel, so widening
    // the window only ever gives more room to the models.
    <div className={cn('flex min-h-0 flex-1 overflow-hidden')}>
      <section
        className={cn(
          'flex min-h-0 min-w-0 flex-col overflow-hidden border-r',
          isMobile ? 'w-1/2 shrink-0 grow-0 basis-1/2' : 'max-w-[46%] shrink',
        )}
        aria-labelledby="provider-selector-heading"
      >
      <div className={cn('flex shrink-0 items-center justify-between gap-2 border-b px-3 py-2', isMobile && 'min-h-10 pr-12')}>
        <div id="provider-selector-heading" className="text-2xs font-medium uppercase tracking-wider text-muted-foreground">Providers</div>
        {locationLabel && (
          <TooltipHint side="left" content={locationLabel}>
          <span className="flex min-w-0 items-center gap-1 text-2xs text-blue-500">
            <Monitor className="h-3 w-3 shrink-0" />
            <span className="truncate">{locationLabel}</span>
          </span>
          </TooltipHint>
        )}
      </div>
      {isProvidersReprobing && (
        <LoadingState label="Checking providers…" variant="inline" className="shrink-0 border-b px-3 py-2" />
      )}
      {repoRuntime?.loading && (
        <LoadingState label="Connecting to device…" variant="inline" className="shrink-0 border-b px-3 py-2" />
      )}
      {!repoRuntime?.loading && scopeNodeOffline && (
        <div className="shrink-0 border-b px-3 py-2 text-xs text-amber-600 dark:text-amber-400">
          {scopeNodeLabel ?? 'This device'} is offline — only Jait (gateway) is available
        </div>
      )}
      {providersError && (
        <LoadingState
          label="Loading providers…"
          error="Couldn’t load providers."
          variant="inline"
          className="shrink-0 border-b px-3 py-2"
          retrying={providersLoading}
          retryLabel="Retry providers"
          onRetry={() => { void refreshProviders({ fresh: true, force: true }) }}
        />
      )}
      <div role="listbox" aria-labelledby="provider-selector-heading" className="min-h-0 flex-1 overflow-y-auto p-1">
        {allowAuto && (
          <button type="button" role="option" aria-selected={auto} onClick={() => handleProviderSelect('auto')}
            className={cn('flex w-full items-center gap-2.5 rounded-sm px-2 py-2 text-left font-medium hover:bg-accent',
              isMobile ? 'gap-1.5 px-1.5 text-xs' : 'text-sm', auto && 'bg-accent/50')}>
            <JaitIcon className="size-icon-md shrink-0" />
            Auto
            {auto && <Check className="ml-auto size-icon-md shrink-0 text-primary" />}
          </button>
        )}
        {providerEntries.map((entry) => {
          const Icon = entry.icon
          const active = entry.value === provider
          // Login works for gateway and device-hosted accounts alike — the
          // gateway proxies the login to whichever device owns the account.
          const showLoginAction = shouldShowProviderLoginAction({
              login: Boolean(entry.auth?.login),
              authenticated: entry.auth?.authenticated ?? null,
              loading: loginActionsHeld || isProviderLoading || isProvidersReprobing || providersLoading || Boolean(repoRuntime?.loading),
            })
            && !(scopeNodeOffline && entry.nodeId !== GATEWAY_NODE_ID)
          const loginBusy = authBusyProvider === entry.value
          const updating = providerActionBusy?.provider === entry.value && providerActionBusy.action === 'update'
          const showUpdateAction = Boolean(entry.update?.updateAvailable)
            && !(scopeNodeOffline && entry.nodeId !== GATEWAY_NODE_ID)
          return (
            <ProviderActionsMenu
              key={entry.value}
              label={entry.label}
              className={cn('rounded-sm', active && 'bg-accent/50')}
              busy={Boolean(providerActionBusy || authBusyProvider)}
              canRefresh={entry.isAvailable}
              canLogout={Boolean(entry.auth?.logout) && entry.auth?.authenticated !== false
                && !(scopeNodeOffline && entry.nodeId !== GATEWAY_NODE_ID)}
              onRefresh={() => { void runProviderAction(entry, 'refresh') }}
              onLogout={() => { void runProviderAction(entry, 'logout') }}
            >
              <div className="flex min-w-0 items-center">
                <TooltipHint side="left" content={[entry.label, !entry.isAvailable && entry.reason ? entry.reason : entry.description].filter(Boolean).join(" — ")}>
                <button
                  type="button"
                  role="option"
                  aria-selected={active}
                  onClick={() => { if (entry.isAvailable) handleProviderSelect(entry.value) }}
                  aria-disabled={!entry.isAvailable}
                  className={cn(
                    'flex min-w-0 flex-1 items-start gap-2.5 rounded-sm px-2 py-2 text-left transition-colors',
                    isMobile && 'gap-1.5 px-1.5 py-1.5',
                    'hover:bg-accent hover:text-accent-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring',
                    !entry.isAvailable && 'cursor-not-allowed opacity-60',
                  )}
                >
                  {entry.iconUrl
                    ? <RemoteProviderLogo url={entry.iconUrl} className="mt-0.5 size-icon-md" />
                    : <Icon className="mt-0.5 size-icon-md shrink-0" />}
                  <div className="min-w-0 flex-1">
                    <div className={cn('flex min-w-0 items-center gap-1.5 font-medium', isMobile ? 'flex-wrap text-xs' : 'text-sm')}>
                      <span className="min-w-0 max-w-full truncate">{entry.label}</span>
                      {!entry.isAvailable && (
                        <span className="flex min-w-0 items-center gap-0.5 truncate text-2xs text-destructive/80">
                          <AlertTriangle className="h-3 w-3" />
                          {entry.reason ? summariseReason(entry.reason) : 'unavailable'}
                        </span>
                      )}
                      {providerActionBusy?.provider === entry.value && !updating && <Loader2 aria-label="Provider action in progress" className="h-3.5 w-3.5 shrink-0 animate-spin text-muted-foreground" />}
                    </div>
                  </div>
                  {active && <Check className="mt-0.5 h-4 w-4 shrink-0 text-primary" />}
                </button>
                </TooltipHint>
                {(showUpdateAction || showLoginAction) && <div className="mr-1 flex shrink-0 items-center gap-0.5">
                {showUpdateAction && (
                  <TooltipHint side="left" content={updating
                    ? `Updating ${entry.label} to ${entry.update?.latestVersion}…`
                    : `Update ${entry.label} CLI from ${entry.update?.currentVersion} to ${entry.update?.latestVersion}`}>
                  <button
                    type="button"
                    aria-label={updating ? `Updating ${entry.label}` : `Update ${entry.label} to ${entry.update?.latestVersion}`}
                    aria-busy={updating}
                    onClick={(event) => {
                      event.preventDefault()
                      event.stopPropagation()
                      void runProviderAction(entry, 'update')
                    }}
                    disabled={Boolean(authBusyProvider || providerActionBusy)}
                    className={cn(
                      'relative inline-flex h-7 w-7 shrink-0 items-center justify-center rounded-md border border-primary/40 bg-primary/10 text-primary transition-colors hover:bg-primary/20',
                      isMobile && 'h-6 w-6',
                      !updating && 'disabled:opacity-50',
                    )}
                  >
                    {updating
                      ? <Loader2 aria-hidden="true" className={cn('animate-spin motion-reduce:animate-none', isMobile ? 'h-3 w-3' : 'h-3.5 w-3.5')} />
                      : <Download className={isMobile ? 'h-3 w-3' : 'h-3.5 w-3.5'} />}
                  </button>
                  </TooltipHint>
                )}
                {showLoginAction && (
                  <TooltipHint side="left" content={`Login to ${entry.label}`}>
                  <button
                    type="button"
                    aria-label={`Login to ${entry.label}`}
                    onClick={(event) => {
                      event.preventDefault()
                      event.stopPropagation()
                      void startLogin(entry.value, entry.label)
                    }}
                    disabled={Boolean(authBusyProvider || providerActionBusy)}
                    className={cn(
                      'inline-flex h-7 w-7 shrink-0 items-center justify-center rounded-md border border-border bg-background text-foreground transition-colors hover:bg-muted disabled:opacity-50',
                      isMobile && 'h-6 w-6',
                    )}
                  >
                    {loginBusy ? <Loader2 className={cn('animate-spin', isMobile ? 'h-3 w-3' : 'h-3.5 w-3.5')} /> : <LogIn className={isMobile ? 'h-3 w-3' : 'h-3.5 w-3.5'} />}
                  </button>
                  </TooltipHint>
                )}
                </div>}
              </div>
            </ProviderActionsMenu>
          )
        })}
        {showMoveToGateway && onMoveToGateway && (
          <>
            <div className="mx-2 my-1 border-t" />
            <button
              type="button"
              onClick={onMoveToGateway}
              className={cn(
                'flex w-full items-start gap-2.5 rounded-sm px-2 py-2 text-left transition-colors',
                'hover:bg-accent hover:text-accent-foreground',
              )}
            >
              <Server className="mt-0.5 h-4 w-4 shrink-0" />
              <div className="min-w-0 flex-1">
                <div className="text-sm font-medium">Move to Gateway</div>
                <div className={cn('text-xs leading-snug text-muted-foreground', isMobile && 'hidden')}>Run this repo on the gateway server instead</div>
              </div>
            </button>
          </>
        )}
      </div>

      </section>

      <section className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden" aria-labelledby="model-selector-heading">
        <div className={cn('flex min-w-0 shrink-0 items-center gap-2 border-b px-3 py-2', isMobile && 'min-h-10 pr-12')}>
          <div id="model-selector-heading" className="shrink-0 text-2xs font-medium uppercase tracking-wider text-muted-foreground">Models</div>
        </div>
      {auto ? (
        <div className="min-h-0 overflow-y-auto p-4 text-sm">
          <p className="font-medium">Choose a model for each task</p>
          <p className="mt-2 text-muted-foreground">System One picks a model for each request and subagent task based on capability and cost.</p>
          {!hasRouter && <p className="mt-3 text-amber-600 dark:text-amber-400">Configure a System One model in Settings before using Auto.</p>}
          <p className="mt-3 text-xs text-muted-foreground">
            {keys?.ARTIFICIAL_ANALYSIS_API_KEY ? 'Auto checks daily for scores and cost per task from ' : 'For daily scores and costs, add a key in Settings for '}
            <a className="underline" href="https://artificialanalysis.ai/" target="_blank" rel="noreferrer">Artificial Analysis</a>.
          </p>
          <button type="button" className="mt-4 rounded-md bg-primary px-3 py-2 font-medium text-primary-foreground" onClick={() => setOpen(false)}>Done</button>
        </div>
      ) : <>
      <div className="flex shrink-0 items-center gap-2 border-b border-border/70 px-3 py-2 focus-within:border-ring">
          <Search className="h-3.5 w-3.5 shrink-0 text-muted-foreground" aria-hidden="true" />
          <input
            ref={inputRef}
            type="text"
            role="combobox"
            aria-label="Search models"
            aria-expanded={!loadingModels && !modelErrorMessage}
            aria-controls="model-selector-listbox"
            aria-autocomplete="list"
            value={search}
            onChange={(event) => setSearch(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === 'ArrowDown' || event.key === 'ArrowUp' || event.key === 'Home' || event.key === 'End' || event.key === 'Enter' || event.key === 'Escape') {
                event.preventDefault()
                event.stopPropagation()
                handleModelListKeyDown(event.nativeEvent)
              }
            }}
            placeholder="Search models..."
            className="h-7 w-full border-0 bg-transparent p-0 text-xs text-foreground outline-none placeholder:text-muted-foreground"
          />
      </div>
      <div className="flex min-h-0 flex-1">
        <div
          ref={attachModelList}
          id="model-selector-listbox"
          role="listbox"
          aria-labelledby="model-selector-heading"
          className={cn('min-h-0 min-w-0 flex-1 overflow-y-auto p-1', (loadingModels || modelErrorMessage) && 'hidden')}
          onKeyDown={(event) => {
            if (event.defaultPrevented) return
            if (['f', 'ArrowDown', 'ArrowUp', 'ArrowLeft', 'ArrowRight', 'Home', 'End', 'Escape'].includes(event.key)) {
              handleModelListKeyDown(event.nativeEvent)
            }
          }}
        >
          {!loadingModels && !modelErrorMessage && modelRows.length > 0 && (
            <div className="relative min-h-0 flex-1" style={{ height: modelVirtualizer.getTotalSize() }}>
              {modelVirtualizer.getVirtualItems().map((virtualRow) => {
                const row = modelRows[virtualRow.index]
                if (row.type === 'header') {
                  const HeaderIcon = row.icon
                  return (
                    <div
                      key={virtualRow.key}
                      data-index={virtualRow.index}
                      ref={modelVirtualizer.measureElement}
                      className="px-1 py-1.5"
                      style={{ position: 'absolute', top: 0, left: 0, width: '100%', transform: `translateY(${virtualRow.start}px)` }}
                    >
                      <TooltipHint content={row.collapsed ? `Expand ${row.label}` : `Collapse ${row.label}`}>
                        <button
                          type="button"
                          aria-expanded={!row.collapsed}
                          onClick={() => toggleSectionCollapsed(row.key)}
                          className={cn(
                            'flex w-full items-center gap-2 bg-transparent px-1.5 py-1 text-left transition-colors',
                            'hover:text-accent-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring',
                          )}
                        >
                          <ChevronDown
                            aria-hidden="true"
                            className={cn('h-3.5 w-3.5 shrink-0 text-muted-foreground transition-transform', row.collapsed && '-rotate-90')}
                          />
                          <span className="flex h-6 w-6 shrink-0 items-center justify-center text-foreground">
                            <HeaderIcon className="h-3.5 w-3.5" />
                          </span>
                          <span className="min-w-0 flex-1 truncate text-xs font-semibold text-foreground">{row.label}</span>
                          <span className="shrink-0 px-1.5 py-0.5 text-3xs font-medium tabular-nums text-muted-foreground">
                            {row.modelCount}
                          </span>
                        </button>
                      </TooltipHint>
                    </div>
                  )
                }
                const favorite = favorites.some((entry) => entry.provider === row.providerId && entry.modelId === row.model.id)
                return (
                  <div
                    key={virtualRow.key}
                    data-index={virtualRow.index}
                    ref={modelVirtualizer.measureElement}
                    style={{ position: 'absolute', top: 0, left: 0, width: '100%', transform: `translateY(${virtualRow.start}px)` }}
                  >
                    <ModelRow
                      model={row.model}
                      selected={model === row.model.id && provider === row.providerId}
                      onSelect={handleModelSelect}
                      onToggleFavorite={toggleFavoriteModel}
                      isFavorite={favorite}
                      stopPropagation
                      highlighted={highlightedIndex === virtualRow.index}
                      mobile={isMobile}
                    />
                  </div>
                )
              })}
            </div>
          )}
          {!loadingModels && !modelErrorMessage && modelRows.length === 0 && (
            <div className="px-3 py-4 text-center text-xs text-muted-foreground">
              {search ? `No models found` : 'No models available'}
            </div>
          )}
        </div>
        {(loadingModels || modelErrorMessage) && (
          <LoadingState
            label="Loading models…"
            variant="inline"
            className="min-h-0 flex-1 content-start self-stretch overflow-y-auto px-3 py-3"
            error={modelErrorMessage}
            retrying={loadingModels && Boolean(modelErrorMessage)}
            retryLabel="Retry models"
            onRetry={() => setModelReloadVersion((version) => version + 1)}
          />
        )}
        {!isMobile && !loadingModels && !modelErrorMessage && <ModelPickerRail sections={railSections} activeRowIndex={highlightedIndex} onJump={handleRailJump} />}
      </div>

      {modelSupportsReasoning && !loadingModels && !separateEffortControl && (
        <div className="shrink-0 border-t px-3 py-2">
          <label className="flex items-center justify-between gap-3 text-xs">
            <span>Reasoning effort</span>
            <select
              aria-label="Reasoning effort"
              disabled={disabled}
              value={reasoningLabel ? (reasoningEffort ?? '') : ''}
              onChange={(event) => handleReasoningEffortChange(event.target.value || null)}
              className="rounded-md border bg-background px-2 py-1 text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring disabled:opacity-50"
            >
              <option value="">Default</option>
              {reasoningEfforts!.map((effort) => <option key={effort.value} value={effort.value}>{effort.label}</option>)}
            </select>
          </label>
        </div>
      )}
      </>}
      </section>
    </div>
  )

  const selectedEffortValue = reasoningLabel ? (reasoningEffort ?? 'default') : 'default'
  const SelectedEffortIcon = selectedEffortValue === 'default' ? Brain : effortIcon(selectedEffortValue)
  const effortControl = separateEffortControl && modelSupportsReasoning && !loadingModels && (
    <Select key={model} value={selectedEffortValue} onValueChange={(value) => handleReasoningEffortChange(value === 'default' ? null : value)} disabled={disabled}>
      <SelectTrigger aria-label="Reasoning effort" className="motion-composer-effort-enter h-10 w-auto shrink-0 gap-1 border-transparent bg-transparent px-2 text-xs font-medium text-muted-foreground shadow-none transition-colors hover:bg-muted/60 hover:text-foreground data-[state=open]:text-foreground focus:ring-0 focus:ring-offset-0 focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring/60 sm:h-8 sm:px-1.5">
        {/* Explicit children: Radix's ItemText portal duplicated the label into the trigger. */}
        <SelectValue>
          <span className="flex items-center gap-1.5">
            <SelectedEffortIcon aria-hidden="true" className="h-3.5 w-3.5" />
            <span className={compact ? 'sr-only' : undefined}>{reasoningLabel ?? 'Default'}</span>
          </span>
        </SelectValue>
      </SelectTrigger>
      <SelectContent>
        <SelectItem value="default"><span className="flex items-center gap-2"><Brain aria-hidden="true" className="h-4 w-4" />Default</span></SelectItem>
        {reasoningEfforts!.map((effort) => {
          const Icon = effortIcon(effort.value)
          return <SelectItem key={effort.value} value={effort.value}><span className="flex items-center gap-2"><Icon aria-hidden="true" className="h-4 w-4" />{effort.label}</span></SelectItem>
        })}
      </SelectContent>
    </Select>
  )

  const loadingTriggerButton = (
    <TooltipHint side={tooltipSide} content="Loading provider…">
      <button
        type="button"
        disabled
        aria-busy="true"
        aria-label="Loading provider"
        className={cn(
          'inline-flex h-10 max-w-full items-center justify-center gap-1.5 rounded-md border border-transparent px-2 py-1 text-sm font-medium text-muted-foreground sm:h-8 sm:px-1.5 sm:text-compact-label',
          'disabled:pointer-events-none disabled:opacity-70',
          className,
        )}
      >
        <LoadingIndicator />
      </button>
    </TooltipHint>
  )

  return (
    <>
      {isProviderLoading ? (
        loadingTriggerButton
      ) : isMobile ? (
        <>
          {triggerWithProviderActions(triggerButton)}
          {effortControl}
          <Dialog open={open} onOpenChange={handleOpenChange}>
            <DialogContent
              showCloseButton={false}
              overlayClassName="bg-black/40"
              onOpenAutoFocus={(event) => event.preventDefault()}
              onCloseAutoFocus={(event) => event.preventDefault()}
              className="!bottom-2 !top-auto !flex !max-w-none !translate-x-0 !translate-y-0 !flex-col !gap-0 !overflow-hidden !rounded-lg !p-0 shadow-lg"
              style={{
                left: '0.5rem',
                right: '0.5rem',
                bottom: 'max(0.5rem, env(safe-area-inset-bottom))',
                top: 'auto',
                width: 'auto',
                maxWidth: 'calc(100vw - 1rem)',
                maxHeight: 'min(36rem, calc(100dvh - 1rem))',
                height: 'min(36rem, calc(100dvh - 1rem))',
                boxSizing: 'border-box',
                transform: 'translateZ(0)',
              }}
            >
              <DialogClose className="absolute right-2 top-1 z-10 inline-flex h-8 w-8 items-center justify-center rounded-md text-muted-foreground opacity-80 transition-colors hover:bg-muted hover:text-foreground hover:opacity-100 focus:outline-none focus:ring-2 focus:ring-ring">
                <X className="h-4 w-4" />
                <span className="sr-only">Close</span>
              </DialogClose>
              <DialogTitle className="sr-only">Provider and model</DialogTitle>
              <DialogDescription className="sr-only">Choose a provider and model</DialogDescription>
              {selectorContent}
            </DialogContent>
          </Dialog>
        </>
      ) : (
        <>
          <Popover open={open} onOpenChange={handleOpenChange}>
            {triggerWithProviderActions(
              <PopoverTrigger asChild disabled={disabled}>
                {triggerButton}
              </PopoverTrigger>,
            )}
            {/* One slim width at every breakpoint. Scaling the popover with the
                viewport (it used to reach 72rem on 2xl screens) stretched the
                provider rail into empty space and left the model list mostly
                blank, so the selector keeps the compact width the layout was
                designed for and only ever shrinks to fit narrow windows. */}
            <PopoverContent
              align="start"
              side="top"
              collisionPadding={8}
              className="flex w-[min(42rem,calc(100vw-1rem))] flex-col overflow-hidden p-0 provider-model-popover"
              style={PROVIDER_SELECTOR_POPOVER_STYLE}
            >
              {selectorContent}
            </PopoverContent>
          </Popover>
          {effortControl}
        </>
      )}
      <ProviderLoginDialog
        login={terminalLogin}
        onClose={() => setTerminalLogin(null)}
        onComplete={() => refreshProviders({ fresh: true, force: true })}
      />
      <Dialog open={Boolean(loginDialog)} onOpenChange={(next) => { if (!next) setLoginDialog(null) }}>
        <DialogContent className="w-[calc(100vw-1.5rem)] max-w-md">
          <DialogHeader>
            <DialogTitle>{loginDialog?.label ?? 'Provider'} login</DialogTitle>
            <DialogDescription>
              {loginDialog?.tone === 'loading'
                ? loginDialog.message
                : loginDialog?.userCode
                  ? 'Use the device code below on the provider login page.'
                  : 'Sign in to your provider account.'}
            </DialogDescription>
          </DialogHeader>
          {loginDialog && (
            <div className="space-y-4">
              {loginDialog.tone !== 'loading' && (
                <div className={cn(
                  'rounded-md border px-3 py-2 text-sm',
                  loginDialog.tone === 'success'
                    ? 'border-emerald-500/25 bg-emerald-500/10 text-emerald-700 dark:text-emerald-300'
                    : 'border-destructive/25 bg-destructive/10 text-destructive',
                )}>
                  {loginDialog.message}
                </div>
              )}
              {loginDialog.tone === 'loading' && (
                <div className="flex items-center gap-2 rounded-md border px-3 py-2 text-sm text-muted-foreground">
                  <Loader2 className="h-4 w-4 animate-spin" />
                  Starting device login...
                </div>
              )}
              {loginDialog.userCode && (
                <div className="space-y-1.5">
                  <div className="text-xs font-medium uppercase tracking-wider text-muted-foreground">Device code</div>
                  <div className="flex min-w-0 items-center gap-2">
                    <code className="min-w-0 flex-1 rounded-md border bg-muted px-3 py-2 text-center font-mono text-lg font-semibold [overflow-wrap:anywhere]">
                      {loginDialog.userCode}
                    </code>
                    <Button variant="outline" size="sm" onClick={() => void copyCode(loginDialog.providerId, loginDialog.userCode!)}>
                      <Copy className="mr-1.5 h-3.5 w-3.5" />
                      {loginDialog.copied ? 'Copied' : 'Copy'}
                    </Button>
                  </div>
                </div>
              )}
              {loginDialog.waitingForCompletion && (
                <div className="flex items-center gap-2 rounded-md border px-3 py-2 text-sm text-muted-foreground">
                  <Loader2 className="h-4 w-4 animate-spin" />
                  Waiting for login completion…
                </div>
              )}
              {loginDialog.requiresCodeInput && (
                <div className="space-y-1.5">
                  <div className="text-xs font-medium uppercase tracking-wider text-muted-foreground">Authorization code</div>
                  <div className="flex min-w-0 items-center gap-2">
                    <input
                      ref={codeInputRef}
                      type="text"
                      placeholder="Paste authorization code…"
                      className="min-w-0 flex-1 rounded-md border bg-background px-3 py-2 font-mono text-sm text-foreground placeholder:text-muted-foreground focus:outline-none focus:ring-1 focus:ring-ring"
                      onKeyDown={(e) => { if (e.key === 'Enter') void sendCode(loginDialog.providerId) }}
                      autoFocus
                    />
                    <Button
                      size="sm"
                      disabled={Boolean(authBusyProvider)}
                      onClick={() => void sendCode(loginDialog.providerId)}
                    >
                      {authBusyProvider ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : 'Submit'}
                    </Button>
                  </div>
                </div>
              )}
            </div>
          )}
          <DialogFooter className="gap-2 sm:gap-0">
            <Button variant="outline" onClick={() => setLoginDialog(null)}>Close</Button>
            {loginDialog?.verificationUri && (
              <Button onClick={() => window.open(loginDialog.verificationUri, '_blank', 'noopener,noreferrer')}>
                <ExternalLink className="mr-1.5 h-4 w-4" />
                Open login page
              </Button>
            )}
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </>
  )
}

interface ModelRowProps {
  model: ModelDef
  selected: boolean
  onSelect: (id: string) => void
  onToggleFavorite: ((model: ModelDef) => void) | null
  isFavorite: boolean
  stopPropagation: boolean
  highlighted: boolean
  mobile: boolean
}

function ModelRow({
  model,
  selected,
  onSelect,
  onToggleFavorite,
  isFavorite,
  stopPropagation,
  highlighted,
  mobile,
}: ModelRowProps) {
  return (
    <div
      role="option"
      aria-selected={selected}
      data-highlighted={highlighted || undefined}
      tabIndex={-1}
      onClick={() => onSelect(model.id)}
      onKeyDown={onToggleFavorite ? (event) => {
        if (event.key === 'Enter' || event.key === ' ') {
          event.preventDefault()
          event.stopPropagation()
          onSelect(model.id)
        } else if (event.key === 'f') {
          event.preventDefault()
          onToggleFavorite(model)
        }
      } : undefined}
      className={cn(
        'group flex w-full cursor-pointer items-center gap-2 px-3 py-1.5 text-left transition-colors',
        mobile && 'gap-1 px-2',
        'focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring',
        highlighted ? 'bg-accent text-accent-foreground' : 'hover:bg-accent hover:text-accent-foreground',
        selected && !highlighted && 'bg-accent/50',
      )}
    >
      <div className="min-w-0 flex-1">
        <div className={cn('flex min-w-0 items-center gap-x-1.5 text-xs font-medium', mobile && 'flex-wrap')}>
          <span className={mobile ? 'min-w-0 [overflow-wrap:anywhere]' : 'truncate'}>{formatModelDisplayLabel(model.name)}</span>
          {model.isDefault && <span className="shrink-0 text-2xs font-normal text-muted-foreground">(default)</span>}
        </div>
        {model.description && (
          <div className="mt-0.5 flex min-w-0 items-center text-[0.6875rem] leading-snug text-muted-foreground/70">
            <span className="min-w-0 truncate">{model.description}</span>
          </div>
        )}
      </div>
      <span className="flex shrink-0 items-center gap-0.5">
        {selected && <Check className="h-3.5 w-3.5 text-primary" />}
        {onToggleFavorite && (
          <TooltipHint content={isFavorite ? 'Remove from favorites' : 'Add to favorites'}>
            <button
              type="button"
              data-favorite-toggle="true"
              aria-label={isFavorite ? `Remove ${formatModelDisplayLabel(model.name)} from favorites` : `Add ${formatModelDisplayLabel(model.name)} to favorites`}
              aria-pressed={isFavorite}
              onClick={stopPropagation ? (event) => {
                event.stopPropagation()
                event.preventDefault()
                onToggleFavorite(model)
              } : () => onToggleFavorite(model)}
              className={cn(
                'inline-flex h-6 w-6 items-center justify-center rounded-sm transition-colors',
                // Hover-reveal is a pointer luxury: on touch the star must always
                // be visible or favorites cannot be managed at all.
                mobile ? 'opacity-100' : 'opacity-0 group-hover:opacity-100 focus-visible:opacity-100',
                isFavorite
                  ? 'opacity-100 text-amber-500 hover:text-amber-400'
                  : 'text-muted-foreground hover:bg-muted hover:text-foreground',
              )}
            >
              <Star className={cn('h-3.5 w-3.5', isFavorite && 'fill-current')} />
            </button>
          </TooltipHint>
        )}
      </span>
    </div>
  )
}
