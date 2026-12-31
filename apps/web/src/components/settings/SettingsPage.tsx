import { guideTab, guideTarget, useGuidedPage, useGuideLinks } from '@/components/app-shell/guide-targets'
import { BrowserSettings } from './BrowserSettings'
import { useConfirmDialog } from '@/components/ui/confirm-dialog'
import { subscribeGatewayRefresh } from '@/lib/gateway-events'
import { LoadingIndicator, LoadingState } from '@/components/ui/loading-state'
import { VoiceSettings } from './VoiceSettings'
import type { WakeWordPreset } from '@/lib/wake-word'
import { MeetingRecordingSettings } from '@/components/meetings/MeetingRecordingSettings'
import { useUrlSearchState } from '@/hooks/useUrlSearchState'
import { SignInMethods } from "./SignInMethods"
import { AccountInvitations } from "./AccountInvitations"
import { DesktopGatewaySetup } from '@/components/onboarding/DesktopGatewaySetup'
import { OpenCodeGoConnection } from './opencode-go-connection'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { toast } from 'sonner'
import { Eye, EyeOff, Key, CheckCircle2, AlertCircle, Loader2, Download, ArrowUpCircle, Home, Search, ArchiveRestore, Folder, ChevronRight, ExternalLink, LogIn, LogOut, Plus, RefreshCw, Trash2, Copy, Watch, Network, Smartphone } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { AndroidAppDownload } from '@/components/android-app-download'
import { Badge } from '@/components/ui/badge'
import { Card } from '@/components/ui/card'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { ToolSettings } from './ToolSettings'
import { ToolApprovalsSettings } from './ToolApprovalsSettings'
import { ExtensionSettings } from './ExtensionSettings'
import { SkillSettings } from './SkillSettings'
import { ChannelSettings } from './ChannelSettings'
import { EmailSettings } from './EmailSettings'
import { CalendarSettings } from './CalendarSettings'
import { UsageSettings } from './UsageSettings'
import { NodesPermissionsTab } from './NodesPermissionsTab'
import { KeyboardShortcutSettings } from './KeyboardShortcutSettings'
import { PatchNotesTooltip } from './PatchNotesTooltip'
import { Switch } from '@/components/ui/switch'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs'
import { Collapsible, CollapsibleTrigger, CollapsibleContent } from '@/components/ui/collapsible'
import { ActivityFeed } from '@/components/activity'
import type { ProjectRecord } from '@/hooks/useProjects'
import { useProviders } from '@/hooks/useProviders'
import type { ActivityEvent } from '@jait/ui-shared'
import type { ChatStreamingAction, SttProvider } from '@/hooks/useAuth'
import type { JaitBackend } from '@/hooks/useAuth'
import type { RuntimeMode } from '@jait/shared'
import { getApiUrl } from '@/lib/gateway-url'
import { cn } from '@/lib/utils'
import { highlightSearchMatchHtml } from './settings-search-highlight'
import { AndroidPermissionsDialog } from './AndroidPermissionsDialog'
import { hasAndroidPermissions } from '@/lib/android-permissions'
import { findRemoteProviderAccount, getGatewayProviderAccounts, shouldShowProviderLoginAction } from './provider-account-actions'
import { getVsCodeThemeSearchTerms } from '@/lib/vscode-theme'
import { scrollBehavior } from '@/lib/motion'
import { importVsCodeThemeFromText, removeVsCodeTheme, setActiveVsCodeTheme, useVsCodeThemeStore } from '@/lib/vscode-theme-store'
import { agentsApi, type ProviderAccount, type ProviderAccountType, type ProviderId } from '@/lib/agents-api'
import { ProviderLoginDialog, type ProviderLoginDialogState } from '@/components/terminal/provider-login-dialog'
import { copyTextToClipboard } from '@/lib/clipboard'
import {
  formatProviderLabel,
  JAIT_BACKEND_DEFAULT_URLS,
  parseJaitBackendInstances,
  serializeJaitBackendInstances,
  type JaitBackendInstanceConfig,
} from '@jait/shared'

import { providerIcon, type ProviderIconComponent } from '@/components/icons/provider-icons'

interface ApiFieldGroup {
  label: string
  fields: readonly string[]
}

/**
 * Device/browser login flows are interactive and can be abandoned. Give the
 * user a generous window (GitHub device codes expire after ~15 minutes) before
 * stopping the completion poll so the login card can never spin forever.
 */
const PROVIDER_LOGIN_TIMEOUT_MS = 10 * 60 * 1000

/**
 * A login popup is opened synchronously (browsers only allow that inside the
 * click) but the device-code request needs a gateway round-trip, which may take
 * seconds while the provider CLI starts. Leaving the window at `about:blank`
 * looks like a broken page, so paint a placeholder immediately and replace it
 * with the real verification URL once the request resolves.
 */
function renderLoginWindowPlaceholder(loginWindow: Window, label: string): void {
  try {
    const doc = loginWindow.document
    doc.title = `Sign in to ${label}`
    const style = doc.createElement('style')
    style.textContent = [
      ':root { color-scheme: light dark; }',
      'body { margin: 0; min-height: 100vh; display: flex; align-items: center; justify-content: center;',
      '  font-family: ui-sans-serif, system-ui, -apple-system, "Segoe UI", sans-serif;',
      '  background: #f8fafc; color: #0f172a; }',
      '@media (prefers-color-scheme: dark) { body { background: #0b1220; color: #e2e8f0; } }',
      'main { max-width: 26rem; padding: 2rem; text-align: center; }',
      'h1 { font-size: 1.125rem; font-weight: 600; margin: 0 0 0.5rem; }',
      'p { margin: 0; font-size: 0.875rem; line-height: 1.5; opacity: 0.75; }',
      '.spinner { width: 1.5rem; height: 1.5rem; margin: 0 auto 1rem; border-radius: 9999px;',
      '  border: 2px solid currentColor; border-top-color: transparent; animation: spin 0.8s linear infinite; opacity: 0.6; }',
      '@keyframes spin { to { transform: rotate(360deg); } }',
    ].join('\n')
    const main = doc.createElement('main')
    const spinner = doc.createElement('div')
    spinner.className = 'spinner'
    spinner.setAttribute('role', 'presentation')
    const heading = doc.createElement('h1')
    heading.textContent = `Sign in to ${label}`
    const message = doc.createElement('p')
    message.textContent = 'Preparing the device authorization request…'
    main.append(spinner, heading, message)
    doc.head.append(style)
    doc.body.append(main)
  } catch {
    // Cross-origin or already-navigated window: the placeholder is cosmetic only.
  }
}

// Chat providers (Perplexity, xAI/Grok, Google Gemini, Moonshot/Kimi, …) are
// configured as Jait backend instances above — no standalone API-key group here.
const API_FIELD_GROUPS: ApiFieldGroup[] = [
  { label: 'Auto model selection', fields: ['ARTIFICIAL_ANALYSIS_API_KEY'] },
  { label: 'System One Model', fields: ['SYSTEM_ONE_BASE_URL', 'SYSTEM_ONE_API_KEY', 'SYSTEM_ONE_MODEL', 'SYSTEM_ONE_TIMEOUT_MS', 'JEV_API_KEY', 'JEV_MODEL'] },
  { label: 'OpenAI services', fields: ['OPENAI_API_KEY', 'OPENAI_WEB_SEARCH_MODEL'] },
  { label: 'Brave Search', fields: ['BRAVE_API_KEY'] },
]

const API_KEY_FIELDS = API_FIELD_GROUPS.flatMap((g) => g.fields) as unknown as readonly string[]

export function mergeApiSettingsDraft(
  apiKeys: Record<string, string>,
  draft: Record<string, string>,
): Record<string, string> {
  const next = { ...apiKeys }
  for (const field of API_KEY_FIELDS) {
    const value = draft[field]
    if (value === undefined) delete next[field]
    else next[field] = value
  }
  return next
}

export interface JaitProviderModelRequirement {
  key: 'system-two' | 'system-one'
  label: string
  description: string
  configured: boolean
  detail: string
}

function countNamedBackendInstances(value: string | undefined): number {
  const raw = value?.trim()
  if (!raw) return 0
  try {
    const parsed: unknown = JSON.parse(raw)
    return Array.isArray(parsed) ? parsed.length : 0
  } catch {
    return 0
  }
}

/**
 * The Jait provider is defined by two models, both freely chosen by the user:
 *  - System Two Model: the reasoning/agent backend, stored as Jait backend instances.
 *  - System One Model: the bounded-decision model, pointing at *any* OpenAI-compatible
 *    endpoint via SYSTEM_ONE_BASE_URL/SYSTEM_ONE_API_KEY/SYSTEM_ONE_MODEL (Jev is only
 *    the fallback when the base URL is empty).
 */
export function getJaitProviderModelRequirements(
  apiKeys: Record<string, string>,
  backendInstanceCount = 0,
): JaitProviderModelRequirement[] {
  const namedInstances = countNamedBackendInstances(apiKeys.JAIT_BACKEND_INSTANCES)
  const backendCount = Math.max(namedInstances, backendInstanceCount)
  const systemTwoConfigured = backendCount > 0

  const baseUrl = apiKeys.SYSTEM_ONE_BASE_URL?.trim() ?? ''
  const apiKey = apiKeys.SYSTEM_ONE_API_KEY?.trim() || apiKeys.JEV_API_KEY?.trim() || ''
  const model = apiKeys.SYSTEM_ONE_MODEL?.trim() || apiKeys.JEV_MODEL?.trim() || ''
  // Matches the gateway resolver: a System One model is defined once a base URL or
  // an API key is present (keyless local endpoints included).
  const systemOneConfigured = Boolean(baseUrl || apiKey)

  return [
    {
      key: 'system-two',
      label: 'System Two Model',
      description: 'Reasoning backend used for agent turns.',
      configured: systemTwoConfigured,
      detail: systemTwoConfigured
        ? `${backendCount} backend instance${backendCount === 1 ? '' : 's'} configured`
        : 'Add at least one Jait backend instance below',
    },
    {
      key: 'system-one',
      label: 'System One Model',
      description: 'Bounded-decision model for the Jait provider (any endpoint).',
      configured: systemOneConfigured,
      detail: systemOneConfigured
        ? `${model || 'default model'} @ ${baseUrl || 'TypeSafe Jev'}`
        : 'Set a SYSTEM_ONE_BASE_URL or key below',
    },
  ]
}

type FieldName = string

type BackendInstanceDraft = Omit<JaitBackendInstanceConfig, 'apiKey' | 'model' | 'numCtx' | 'type'> & {
  type: JaitBackend | ''
  apiKey: string
  model: string
  numCtx: string
}

type BackendIcon = ProviderIconComponent

// Icons resolve through the shared brand library (`providerIcon`) keyed by
// backend type — the same mapping the provider selector and usage modal use,
// so e.g. OmniRoute shows its route glyph here instead of the generic
// network fallback it had when this list imported glyphs directly.
const BACKEND_OPTIONS: Array<{
  type: JaitBackend
  label: string
  description: string
  icon: BackendIcon
}> = [
  { type: 'openai', label: 'OpenAI-compatible', description: 'OpenAI or any compatible /v1 API endpoint.', icon: providerIcon('openai') },
  { type: 'opencode-go', label: 'OpenCode Go', description: 'Coding models included in your OpenCode Go subscription.', icon: providerIcon('opencode-go') },
  { type: 'openrouter', label: 'OpenRouter', description: 'Hosted access to many model providers through one API.', icon: providerIcon('openrouter') },
  { type: 'ollama', label: 'Ollama', description: 'A local or remote Ollama server with its own model library.', icon: providerIcon('ollama') },
  { type: 'omniroute', label: 'OmniRoute', description: 'A local model router with automatic provider selection.', icon: providerIcon('omniroute') },
  { type: 'gemini', label: 'Gemini', description: 'Google Gemini through its OpenAI-compatible endpoint.', icon: providerIcon('gemini') },
  { type: 'anthropic', label: 'Anthropic', description: 'Anthropic Claude through its OpenAI-compatible endpoint.', icon: providerIcon('anthropic') },
  { type: 'grok', label: 'Grok', description: 'xAI Grok models via the xAI API.', icon: providerIcon('grok') },
  { type: 'perplexity', label: 'Perplexity', description: 'Perplexity reasoning and search models.', icon: providerIcon('perplexity') },
  { type: 'moonshot', label: 'Moonshot', description: 'Moonshot AI (Kimi) via its OpenAI-compatible endpoint.', icon: providerIcon('moonshot') },
  { type: 'kimi', label: 'Kimi', description: 'Kimi (Moonshot AI) via its OpenAI-compatible endpoint.', icon: providerIcon('kimi') },
  { type: 'vllm', label: 'vLLM', description: 'A local or remote vLLM server with an OpenAI-compatible endpoint.', icon: providerIcon('vllm') },
]

function legacyBackendDraft(
  type: JaitBackend,
  apiKeys: Record<string, string>,
): BackendInstanceDraft {
  if (type === 'openrouter') {
    return {
      id: 'legacy-openrouter',
      type,
      name: 'OpenRouter',
      baseUrl: JAIT_BACKEND_DEFAULT_URLS.openrouter,
      apiKey: apiKeys.OPENROUTER_API_KEY ?? '',
      model: '',
      numCtx: '',
    }
  }
  if (type === 'ollama') {
    return {
      id: 'legacy-ollama',
      type,
      name: 'Local Ollama',
      baseUrl: apiKeys.OLLAMA_URL?.trim() || JAIT_BACKEND_DEFAULT_URLS.ollama,
      apiKey: '',
      model: apiKeys.OLLAMA_MODEL ?? '',
      numCtx: apiKeys.OLLAMA_NUM_CTX ?? '',
    }
  }
  if (type === 'omniroute') {
    return {
      id: 'legacy-omniroute',
      type,
      name: 'Local OmniRoute',
      baseUrl: apiKeys.OMNIROUTE_BASE_URL?.trim() || JAIT_BACKEND_DEFAULT_URLS.omniroute,
      apiKey: apiKeys.OMNIROUTE_API_KEY ?? '',
      model: apiKeys.OMNIROUTE_MODEL ?? '',
      numCtx: '',
    }
  }
  if (type === 'gemini') {
    return {
      id: 'legacy-gemini',
      type,
      name: 'Google Gemini',
      baseUrl: apiKeys.GEMINI_BASE_URL?.trim() || JAIT_BACKEND_DEFAULT_URLS.gemini,
      apiKey: apiKeys.GEMINI_API_KEY ?? '',
      model: apiKeys.GEMINI_MODEL ?? '',
      numCtx: '',
    }
  }
  if (type === 'anthropic') {
    return {
      id: 'legacy-anthropic',
      type,
      name: 'Anthropic',
      baseUrl: apiKeys.ANTHROPIC_BASE_URL?.trim() || JAIT_BACKEND_DEFAULT_URLS.anthropic,
      apiKey: apiKeys.ANTHROPIC_API_KEY ?? '',
      model: apiKeys.ANTHROPIC_MODEL ?? '',
      numCtx: '',
    }
  }
  if (type === 'grok') {
    return {
      id: 'legacy-grok',
      type,
      name: 'Grok',
      baseUrl: apiKeys.XAI_BASE_URL?.trim() || JAIT_BACKEND_DEFAULT_URLS.grok,
      apiKey: apiKeys.XAI_API_KEY ?? '',
      model: apiKeys.GROK_MODEL ?? '',
      numCtx: '',
    }
  }
  if (type === 'perplexity') {
    return {
      id: 'legacy-perplexity',
      type,
      name: 'Perplexity',
      baseUrl: JAIT_BACKEND_DEFAULT_URLS.perplexity,
      apiKey: apiKeys.PERPLEXITY_API_KEY ?? '',
      model: apiKeys.PERPLEXITY_MODEL ?? '',
      numCtx: '',
    }
  }
  if (type === 'moonshot') {
    return {
      id: 'legacy-moonshot',
      type,
      name: 'Moonshot',
      baseUrl: apiKeys.MOONSHOT_BASE_URL?.trim() || JAIT_BACKEND_DEFAULT_URLS.moonshot,
      apiKey: apiKeys.MOONSHOT_API_KEY ?? '',
      model: apiKeys.MOONSHOT_MODEL ?? '',
      numCtx: '',
    }
  }
  if (type === 'kimi') {
    return {
      id: 'legacy-kimi',
      type,
      name: 'Kimi',
      baseUrl: apiKeys.KIMI_BASE_URL?.trim() || JAIT_BACKEND_DEFAULT_URLS.kimi,
      apiKey: apiKeys.MOONSHOT_API_KEY ?? '',
      model: apiKeys.KIMI_MODEL ?? '',
      numCtx: '',
    }
  }
  if (type === 'vllm') {
    return {
      id: 'legacy-vllm',
      type,
      name: 'Local vLLM',
      baseUrl: JAIT_BACKEND_DEFAULT_URLS.vllm,
      apiKey: '',
      model: '',
      numCtx: '',
    }
  }
  return {
    id: 'legacy-openai',
    type,
    name: 'OpenAI',
    baseUrl: apiKeys.OPENAI_BASE_URL?.trim() || JAIT_BACKEND_DEFAULT_URLS.openai,
    apiKey: apiKeys.OPENAI_API_KEY ?? '',
    model: apiKeys.OPENAI_MODEL ?? '',
    numCtx: '',
  }
}

export function getBackendInstanceDrafts(
  apiKeys: Record<string, string>,
  selectedBackend: JaitBackend,
): BackendInstanceDraft[] {
  const configured = parseJaitBackendInstances(apiKeys.JAIT_BACKEND_INSTANCES)
  if (configured.length > 0) {
    return configured.map((instance) => ({
      ...instance,
      apiKey: instance.apiKey ?? '',
      model: instance.model ?? '',
      numCtx: instance.numCtx ? String(instance.numCtx) : '',
    }))
  }

  const legacyTypes = new Set<JaitBackend>([selectedBackend])
  if (apiKeys.OPENAI_API_KEY || apiKeys.OPENAI_BASE_URL) legacyTypes.add('openai')
  if (apiKeys.OPENROUTER_API_KEY) legacyTypes.add('openrouter')
  if (apiKeys.OLLAMA_URL || apiKeys.OLLAMA_MODEL) legacyTypes.add('ollama')
  if (apiKeys.OMNIROUTE_BASE_URL || apiKeys.OMNIROUTE_API_KEY) legacyTypes.add('omniroute')
  if (apiKeys.GEMINI_API_KEY || apiKeys.GEMINI_BASE_URL || apiKeys.GEMINI_MODEL) legacyTypes.add('gemini')
  if (apiKeys.ANTHROPIC_API_KEY || apiKeys.ANTHROPIC_BASE_URL) legacyTypes.add('anthropic')
  if (apiKeys.XAI_API_KEY || apiKeys.XAI_BASE_URL || apiKeys.GROK_MODEL) legacyTypes.add('grok')
  if (apiKeys.PERPLEXITY_API_KEY) legacyTypes.add('perplexity')
  if (apiKeys.MOONSHOT_API_KEY || apiKeys.MOONSHOT_BASE_URL) legacyTypes.add('moonshot')
  if (apiKeys.KIMI_BASE_URL || apiKeys.KIMI_MODEL) legacyTypes.add('kimi')
  return [...legacyTypes].map((type) => legacyBackendDraft(type, apiKeys))
}

/** Map field prefix → shared brand icon component */
const FIELD_ICON: Record<string, React.ComponentType<{ size?: number; className?: string }>> = {
  OPENAI: providerIcon('openai'),
  ELEVENLABS: Key as React.ComponentType<{ size?: number; className?: string }>,
  HA: Home as React.ComponentType<{ size?: number; className?: string }>,
}

function getFieldIcon(field: FieldName): React.ComponentType<{ size?: number; className?: string }> | null {
  const prefix = field.split('_')[0]
  return FIELD_ICON[prefix] ?? null
}

/** Is this a secret/key field that should be masked? */
function isSecretField(field: string): boolean {
  return field.endsWith('_KEY') || field.endsWith('_URL')
}

export function settingsSaveErrorMessage(error: unknown): string {
  const reason = error instanceof Error ? error.message.trim() : ''
  if (!reason) return 'Could not save API settings. Check the gateway connection and try again. Your edits are preserved.'
  return `Could not save API settings. ${reason}${/[.!?]$/.test(reason) ? '' : '.'} Your edits are preserved.`
}

interface PendingProviderAccount {
  nodeId: string
  accountId: string
  providerType: string
  label: string
}

function providerAccountRowKey(nodeId: string | undefined, providerId: string): string {
  return `${nodeId || 'gateway'}:${providerId}`
}

const API_URL = getApiUrl()

export interface UpdateInfo {
  currentVersion: string
  latestVersion: string
  hasUpdate: boolean
  downloadUrl?: string | null
  wearDownloadUrl?: string | null
}

/** Patch notes for a single GitHub release (commit diff since the prior release). */
export interface ReleaseNote {
  version: string
  name: string
  publishedAt: string
  url: string
  previousVersion: string
  commits: Array<{ message: string; sha: string; date: string }>
}

interface WearStatus {
  connected: boolean
  directTransferSupported: boolean
  watches: Array<{
    id: string
    name: string
    nearby: boolean
    directTransferSupported: boolean
    /** Installed watch app version, when the watch has reported it. */
    version?: string
    versionCode?: number
  }>
}

type SettingsTab = 'browser' | 'general' | 'voice' | 'api' | 'tools' | 'extensions' | 'skills' | 'email' | 'channels' | 'shortcuts' | 'usage' | 'activity' | 'nodes' | 'changelog'

const SETTINGS_TAB_LABELS: Record<SettingsTab, string> = {
  general: 'General',
  browser: 'Browser',
  voice: 'Voice',
  api: 'API',
  tools: 'Tools',
  extensions: 'Extensions',
  skills: 'Skills',
  email: 'Mail & Calendar',
  channels: 'Channels',
  shortcuts: 'Shortcuts',
  usage: 'Usage',
  activity: 'Activity',
  nodes: 'Nodes & Permissions',
  changelog: 'Changelog',
}

interface SettingsPageProps {
  focusNodeId: string | null
  username: string
  token: string | null
  apiKeys: Record<string, string>
  onSaveApiKeys: (next: Record<string, string>) => Promise<void>
  sttProvider: SttProvider
  wakeWordEnabled?: boolean
  wakeWordPreset?: WakeWordPreset
  onWakeWordPresetChange?: (preset: WakeWordPreset) => void
  wakeWordSupported?: boolean
  wakeWordError?: string | null
  onToggleWakeWord?: () => void
  onSttProviderChange: (next: SttProvider) => Promise<void>
  defaultChatRuntimeMode: RuntimeMode
  onDefaultChatRuntimeModeChange: (next: RuntimeMode) => Promise<void>
  defaultAgentSandbox?: boolean
  onDefaultAgentSandboxChange?: (next: boolean) => Promise<void>
  chatStreamingAction: ChatStreamingAction
  onChatStreamingActionChange: (next: ChatStreamingAction) => Promise<void>
  jaitBackend: JaitBackend
  onJaitBackendChange: (next: JaitBackend) => Promise<void>
  onClearArchive: () => Promise<number>
  onClearArchivedProjects: () => Promise<number>
  onFetchArchivedProjects: () => Promise<ProjectRecord[]>
  onRestoreProject: (projectId: string) => Promise<boolean>
  activityEvents?: ActivityEvent[]
  updateInfo: UpdateInfo | null
  updateChecking: boolean
  onCheckUpdate: () => void
  onApplyUpdate: () => void
  updateApplying: boolean
  desktopUpdateLabel?: string | null
  releases: ReleaseNote[] | null
  releasesLoading: boolean
  onCheckChangelog: () => void
  platform: 'web' | 'desktop' | 'capacitor'
}

export function SettingsPage({
  focusNodeId,
  username,
  token,
  apiKeys,
  onSaveApiKeys,
  sttProvider,
  wakeWordEnabled,
  wakeWordPreset,
  onWakeWordPresetChange,
  wakeWordSupported,
  wakeWordError,
  onToggleWakeWord,
  onSttProviderChange,
  defaultChatRuntimeMode,
  onDefaultChatRuntimeModeChange,
  defaultAgentSandbox = false,
  onDefaultAgentSandboxChange,
  chatStreamingAction,
  onChatStreamingActionChange,
  jaitBackend,
  onJaitBackendChange,
  onClearArchive,
  onClearArchivedProjects,
  onFetchArchivedProjects,
  onRestoreProject,
  activityEvents,
  updateInfo,
  updateChecking,
  onCheckUpdate,
  onApplyUpdate,
  updateApplying,
  desktopUpdateLabel,
  releases,
  releasesLoading,
  onCheckChangelog,
  platform,
}: SettingsPageProps) {
  const confirm = useConfirmDialog()
  const [draft, setDraft] = useState<Record<string, string>>(apiKeys)
  const [saving, setSaving] = useState(false)
  const [savingDefaultChatRuntimeMode, setSavingDefaultChatRuntimeMode] = useState(false)
  const [savingDefaultAgentSandbox, setSavingDefaultAgentSandbox] = useState(false)

  const saveDefaultChatRuntimeMode = async (mode: RuntimeMode) => {
    setSavingDefaultChatRuntimeMode(true)
    try {
      await onDefaultChatRuntimeModeChange(mode)
    } catch {
      toast.error('Could not save the default access mode. Please try again.')
    } finally {
      setSavingDefaultChatRuntimeMode(false)
    }
  }

  const saveDefaultAgentSandbox = async (enabled: boolean) => {
    if (!onDefaultAgentSandboxChange) return
    setSavingDefaultAgentSandbox(true)
    try {
      await onDefaultAgentSandboxChange(enabled)
    } catch {
      toast.error('Could not save the Docker sandbox setting. Please try again.')
    } finally {
      setSavingDefaultAgentSandbox(false)
    }
  }
  const [maxRoundsDraft, setMaxRoundsDraft] = useState<string>(apiKeys['JAIT_MAX_ROUNDS'] ?? '')
  const [savingMaxRounds, setSavingMaxRounds] = useState(false)
  const [backendInstancesDraft, setBackendInstancesDraft] = useState<BackendInstanceDraft[]>(
    () => getBackendInstanceDrafts(apiKeys, jaitBackend),
  )
  const [backendTestingId, setBackendTestingId] = useState<string | null>(null)
  const [backendTestResults, setBackendTestResults] = useState<Record<string, { ok: boolean; message: string }>>({})
  const backendInstanceRefs = useRef(new Map<string, HTMLDivElement>())
  const pendingBackendInstanceId = useRef<string | null>(null)
  const [clearing, setClearing] = useState(false)
  const [clearingProjects, setClearingProjects] = useState(false)
  const [archivedProjects, setArchivedProjects] = useState<ProjectRecord[]>([])
  const [loadingArchived, setLoadingArchived] = useState(false)
  const [restoringId, setRestoringId] = useState<string | null>(null)
  const [status, setStatus] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [envSet, setEnvSet] = useState<Record<string, boolean>>({})
  const [visible, setVisible] = useState<Record<string, boolean>>({})
  // Provider data comes from the shared store so this page, the chat pickers
  // and the automation hook never disagree about what exists.
  const { providers: allProviders, remoteProviders: remoteProviderNodes, loading: providerSnapshotLoading, error: providerSnapshotError, refresh: refreshProviderSnapshot } = useProviders()
  // Device accounts are rendered from `remoteProviderNodes` further down, so the
  // gateway list must exclude them to avoid listing the same account twice.
  const [configuredProviderAccounts, setConfiguredProviderAccounts] = useState<ProviderAccount[]>([])
  const [providerAccountTypes, setProviderAccountTypes] = useState<ProviderAccountType[]>([])
  const providerAccounts = useMemo(
    () => getGatewayProviderAccounts(allProviders, configuredProviderAccounts, providerAccountTypes),
    [allProviders, configuredProviderAccounts, providerAccountTypes],
  )
  const [newProviderAccountType, setNewProviderAccountType] = useState('')
  const [newProviderAccountNodeId, setNewProviderAccountNodeId] = useState('gateway')
  const [newProviderAccountLabel, setNewProviderAccountLabel] = useState('')
  const [providerAccountMutationBusy, setProviderAccountMutationBusy] = useState(false)
  const [providerAccountsLoading, setProviderAccountsLoading] = useState(false)
  const [providerAccountsError, setProviderAccountsError] = useState<string | null>(null)
  const providerAccountRefs = useRef(new Map<string, HTMLDivElement>())
  const [pendingProviderAccount, setPendingProviderAccount] = useState<PendingProviderAccount | null>(null)
  const [omniRouteTesting, setOmniRouteTesting] = useState(false)
  const [omniRouteResult, setOmniRouteResult] = useState<{ ok: boolean; message: string } | null>(null)
  const [providerLogoutBusy, setProviderLogoutBusy] = useState<ProviderId | null>(null)
  const [providerLoginBusy, setProviderLoginBusy] = useState<ProviderId | null>(null)
  const [terminalLogin, setTerminalLogin] = useState<ProviderLoginDialogState | null>(null)
  const [providerLoginInstructions, setProviderLoginInstructions] = useState<{
    providerId: ProviderId
    message: string
    userCode?: string
    verificationUri?: string
    requiresCodeInput?: boolean
    copied?: boolean
    waitingForCompletion?: boolean
  } | null>(null)
  const [providerLoginCode, setProviderLoginCode] = useState('')
  const guided = useGuidedPage()
  const guideLinks = useGuideLinks()
  const [tab, setActiveTab] = useUrlSearchState('settings', 'tab', () => {
    if (guided) return guideLinks?.settingsTab ?? 'general'
    if (focusNodeId) return 'nodes'
    try {
      const saved = window.localStorage.getItem('jait.settings.activeTab')
      return saved && Object.hasOwn(SETTINGS_TAB_LABELS, saved) ? saved as SettingsTab : 'general'
    } catch { return 'general' }
  })
  const activeTab = Object.hasOwn(SETTINGS_TAB_LABELS, tab) ? tab as SettingsTab : 'general'
  // A tab specified by a link stays selected until the user edits the search.
  const linkedTabRef = useRef(guided || typeof window === 'undefined' ? null : new URLSearchParams(window.location.search).get('tab'))
  useEffect(() => {
    if (guided) return
    const restore = () => { linkedTabRef.current = new URLSearchParams(window.location.search).get('tab') }
    window.addEventListener('popstate', restore)
    return () => window.removeEventListener('popstate', restore)
  }, [guided])
  const settingsRootRef = useRef<HTMLDivElement | null>(null)
  const tabsListRef = useRef<HTMLDivElement | null>(null)
  const [desktopTitlebar, setDesktopTitlebar] = useState<HTMLElement | null>(null)
  useEffect(() => {
    if (platform !== 'desktop' || typeof document === 'undefined') {
      setDesktopTitlebar(null)
      return
    }
    const updateTitlebar = () => {
      const next = document.querySelector<HTMLElement>('[data-desktop-titlebar]')
      setDesktopTitlebar((current) => current === next ? current : next)
    }
    updateTitlebar()
    const observer = new MutationObserver(updateTitlebar)
    observer.observe(document.body, { childList: true, subtree: true })
    return () => observer.disconnect()
  }, [platform])
  const desktopHeaderTarget = platform === 'desktop' ? desktopTitlebar : null
  useEffect(() => {
    const list = tabsListRef.current
    const selected = list?.querySelector('[aria-selected="true"]')
    if (!list || !selected || list.clientWidth === 0) return
    const viewport = list.getBoundingClientRect()
    const tab = selected.getBoundingClientRect()
    if (tab.left < viewport.left) list.scrollLeft += tab.left - viewport.left
    if (tab.right > viewport.right) list.scrollLeft += tab.right - viewport.right
  }, [activeTab])
  useEffect(() => {
    if (guided) return
    try { window.localStorage.setItem('jait.settings.activeTab', activeTab) } catch { /* storage may be disabled */ }
    let scroller = settingsRootRef.current?.parentElement
    while (scroller && !['auto', 'scroll'].includes(window.getComputedStyle(scroller).overflowY)) {
      scroller = scroller.parentElement
    }
    const key = `jait.settings.scroll.${activeTab}`
    let saved = 0
    try { saved = Math.max(0, Number(window.sessionStorage.getItem(key)) || 0) } catch { /* storage may be disabled */ }
    let restoring = true
    const restore = () => {
      // A delayed restore must not undo a newly revealed row or a field interaction.
      const activeElement = document.activeElement
      const focusWithinSettings = settingsRootRef.current?.contains(activeElement)
        || (activeElement instanceof Element && Boolean(activeElement.closest('[data-settings-desktop-header]')))
      const focusWithinSectionNav = activeElement instanceof Element
        && Boolean(activeElement.closest('[data-settings-header]'))
      if (scroller && !focusNodeId && (!focusWithinSettings || focusWithinSectionNav)) scroller.scrollTop = saved
    }
    const frame = window.requestAnimationFrame(restore)
    const timer = window.setTimeout(() => { restore(); restoring = false }, 250)
    const onScroll = () => {
      if (restoring) return
      try { window.sessionStorage.setItem(key, String(scroller?.scrollTop ?? 0)) } catch { /* storage may be disabled */ }
    }
    scroller?.addEventListener('scroll', onScroll, { passive: true })
    return () => {
      window.cancelAnimationFrame(frame)
      window.clearTimeout(timer)
      scroller?.removeEventListener('scroll', onScroll)
    }
  }, [activeTab, focusNodeId, guided])
  const [search, setSearch] = useUrlSearchState('settings', 'q', () => {
    if (guided) return ''
    try { return window.sessionStorage.getItem('jait.settings.search') ?? '' } catch { return '' }
  })
  useEffect(() => {
    if (focusNodeId) {
      setActiveTab('nodes')
      setSearch('')
    }
  }, [focusNodeId])
  useEffect(() => {
    if (guided) return
    try { window.sessionStorage.setItem('jait.settings.search', search) } catch { /* storage may be disabled */ }
  }, [search, guided])
  const fileInputRef = useRef<HTMLInputElement | null>(null)
  const { importedThemes, activeTheme } = useVsCodeThemeStore()

  // ── Desktop close-to-tray setting ───────────────────────────────
  const [closeOnWindowClose, setCloseOnWindowClose] = useState(false)
  const [appVersion, setAppVersion] = useState<string | null>(null)
  const [wearStatus, setWearStatus] = useState<WearStatus | null>(null)
  const [wearStatusLoading, setWearStatusLoading] = useState(false)
  const [wearUpdating, setWearUpdating] = useState(false)
  // ── Desktop launch-on-startup setting ───────────────────────────
  const [launchAtLogin, setLaunchAtLogin] = useState(false)
  const [launchAtLoginSupported, setLaunchAtLoginSupported] = useState(true)
  useEffect(() => {
    if (platform !== 'desktop' || !window.jaitDesktop?.getInfo) return
    void window.jaitDesktop.getInfo().then((info) => {
      if (info.appVersion) setAppVersion(info.appVersion)
    })
  }, [platform])
  const refreshWearStatus = useCallback(async () => {
    if (platform !== 'capacitor') return
    const appUpdater = (window as any).Capacitor?.Plugins?.AppUpdater
    if (!appUpdater?.getWearStatus) return
    setWearStatusLoading(true)
    try {
      setWearStatus(await appUpdater.getWearStatus() as WearStatus)
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Could not check the connected watch')
    } finally {
      setWearStatusLoading(false)
    }
  }, [platform])
  useEffect(() => {
    void refreshWearStatus()
  }, [refreshWearStatus])
  const handleWearUpdate = useCallback(async () => {
    const wearDownloadUrl = updateInfo?.wearDownloadUrl
    const appUpdater = (window as any).Capacitor?.Plugins?.AppUpdater
    if (!wearDownloadUrl) {
      toast.error('No signed Wear OS APK found on the latest release')
      return
    }
    if (!appUpdater?.updateWearApp) {
      toast.error('Watch updates require a newer Android app')
      return
    }
    setWearUpdating(true)
    try {
      toast.info('Downloading the watch update to your phone...')
      const result = await appUpdater.updateWearApp({ url: wearDownloadUrl }) as {
        directTransfers?: number
        legacyTransfers?: number
      }
      const directTransfers = result.directTransfers ?? 0
      const legacyTransfers = result.legacyTransfers ?? 0
      if (directTransfers > 0) {
        toast.success('Watch update sent. Finish the installation on your watch.')
      } else if (legacyTransfers > 0) {
        toast.success('Watch update started. Follow the installation prompt on your watch.')
      } else {
        toast.error('No connected watch received the update')
      }
      await refreshWearStatus()
    } catch (err) {
      toast.error(err instanceof Error ? err.message : 'Could not update the watch app')
    } finally {
      setWearUpdating(false)
    }
  }, [refreshWearStatus, updateInfo?.wearDownloadUrl])
  useEffect(() => {
    if (platform !== 'desktop' || !window.jaitDesktop?.getSetting) return
    void window.jaitDesktop.getSetting('closeOnWindowClose', false).then((v) => {
      setCloseOnWindowClose(v === true)
    })
  }, [platform])
  useEffect(() => {
    if (platform !== 'desktop' || !window.jaitDesktop?.getLoginItem) return
    void window.jaitDesktop.getLoginItem().then((res) => {
      setLaunchAtLogin(res.enabled)
      setLaunchAtLoginSupported(res.supported)
    })
  }, [platform])

  useEffect(() => {
    setDraft(apiKeys)
    setMaxRoundsDraft(apiKeys['JAIT_MAX_ROUNDS'] ?? '')
    setBackendInstancesDraft(getBackendInstanceDrafts(apiKeys, jaitBackend))
  }, [apiKeys, jaitBackend])

  const maxRoundsDirty = (maxRoundsDraft.trim()) !== (apiKeys['JAIT_MAX_ROUNDS'] ?? '')
  const handleSaveMaxRounds = async () => {
    setSavingMaxRounds(true)
    setError(null)
    setStatus(null)
    try {
      const next = { ...apiKeys }
      const trimmed = maxRoundsDraft.trim()
      if (trimmed) next['JAIT_MAX_ROUNDS'] = trimmed
      else delete next['JAIT_MAX_ROUNDS']
      await onSaveApiKeys(next)
      setStatus('Agent checkpoint interval saved.')
    } catch (err) {
      setError(settingsSaveErrorMessage(err))
    } finally {
      setSavingMaxRounds(false)
    }
  }

  const savedBackendInstances = getBackendInstanceDrafts(apiKeys, jaitBackend)
  const backendInstancesDirty = JSON.stringify(backendInstancesDraft) !== JSON.stringify(savedBackendInstances)
  const backendInstancesValid = backendInstancesDraft.length > 0 && backendInstancesDraft.every((instance) => (
    instance.type
    && instance.name.trim()
    && instance.baseUrl.trim()
    && (!instance.numCtx.trim() || Number(instance.numCtx) >= 2048)
  ))
  // The Jait provider is only fully defined once both models are chosen: a System Two
  // Model (reasoning backend instances) and a System One Model (any OpenAI-compatible
  // endpoint). System One is still only enforced when the user touches its fields so
  // unrelated settings can always be saved.
  const jaitModelRequirements = getJaitProviderModelRequirements(
    draft,
    backendInstancesDraft.filter((instance) => instance.type && instance.name.trim() && instance.baseUrl.trim()).length,
  )
  const systemOneDirty = API_KEY_FIELDS.some(
    (field) => field.startsWith('SYSTEM_ONE_') && (draft[field] ?? '') !== (apiKeys[field] ?? ''),
  )
  const systemOneConfigured = jaitModelRequirements.some(
    (requirement) => requirement.key === 'system-one' && requirement.configured,
  )
  const backendInstancesInvalid = backendInstancesDirty && !backendInstancesValid
  const systemOneInvalid = systemOneDirty && !systemOneConfigured
  const saveBlockedByJaitModels = backendInstancesInvalid || systemOneInvalid
  const handleTestBackendInstance = async (instance: BackendInstanceDraft) => {
    setBackendTestingId(instance.id)
    setBackendTestResults((prev) => ({ ...prev, [instance.id]: { ok: false, message: 'Testing…' } }))
    try {
      const res = await fetch(`${API_URL}/api/providers/backend/test`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json', Authorization: `Bearer ${token}` },
        body: JSON.stringify({
          backend: instance.type,
          base_url: instance.baseUrl.trim(),
          api_key: instance.apiKey.trim(),
          model: instance.model.trim(),
        }),
      })
      const data = (await res.json()) as {
        ok?: boolean
        error?: string
        modelCount?: number
        latencyMs?: number
        sampleModels?: string[]
        authenticated?: boolean
        modelPresent?: boolean
      }
      if (data.ok) {
        const sample = data.sampleModels?.length ? ` (e.g. ${data.sampleModels.join(', ')})` : ''
        const auth = data.authenticated ? 'with API key' : 'keyless'
        const model = data.modelPresent !== undefined
          ? (data.modelPresent ? ', default model found' : ', default model not found')
          : ''
        setBackendTestResults({
          ...backendTestResults,
          [instance.id]: {
            ok: true,
            message: `Reachable in ${data.latencyMs}ms — ${data.modelCount} models, ${auth}${sample}${model}`,
          },
        })
      } else {
        setBackendTestResults({
          ...backendTestResults,
          [instance.id]: { ok: false, message: data.error ?? 'Connection failed' },
        })
      }
    } catch (err) {
      setBackendTestResults({
        ...backendTestResults,
        [instance.id]: { ok: false, message: err instanceof Error ? err.message : 'Connection failed' },
      })
    } finally {
      setBackendTestingId(null)
    }
  }
  const handleAddBackendInstance = () => {
    const id = globalThis.crypto?.randomUUID?.() ?? `backend-${Date.now()}`
    pendingBackendInstanceId.current = id
    setBackendInstancesDraft((instances) => [
      ...instances,
      {
        id,
        type: '',
        name: '',
        baseUrl: '',
        apiKey: '',
        model: '',
        numCtx: '',
      },
    ])
  }
  const updateBackendInstance = (id: string, patch: Partial<BackendInstanceDraft>) => {
    setBackendInstancesDraft((instances) => instances.map((instance) => {
      if (instance.id !== id) return instance
      if (patch.type && patch.type !== instance.type) {
        const option = BACKEND_OPTIONS.find((candidate) => candidate.type === patch.type)
        return {
          ...instance,
          ...patch,
          name: option?.label ?? instance.name,
          baseUrl: JAIT_BACKEND_DEFAULT_URLS[patch.type],
          apiKey: '',
          model: '',
          numCtx: '',
        }
      }
      return { ...instance, ...patch }
    }))
  }

  useEffect(() => {
    const id = pendingBackendInstanceId.current
    if (!id) return
    const element = backendInstanceRefs.current.get(id)
    if (!element) return
    pendingBackendInstanceId.current = null
    element.scrollIntoView({ behavior: scrollBehavior(), block: 'center' })
    const field = element.querySelector<HTMLElement>('[data-backend-instance-type]')
    const target = field ?? element
    target.focus({ preventScroll: true })
  }, [backendInstancesDraft])

  const isDirty = API_KEY_FIELDS.some((field) => (draft[field] ?? '') !== (apiKeys[field] ?? '')) || backendInstancesDirty

  const loadProviderAccounts = useCallback(async () => {
    if (!token) return
    setProviderAccountsLoading(true)
    try {
      const [, accountData] = await Promise.all([
        refreshProviderSnapshot({ fresh: true, force: true }),
        agentsApi.listProviderAccounts(),
      ])
      setProviderAccountsError(null)
      setConfiguredProviderAccounts(accountData.accounts)
      setProviderAccountTypes(accountData.providerTypes)
      setNewProviderAccountType((current) => (
        accountData.providerTypes.some((type) => type.providerType === current)
          ? current
          : (accountData.providerTypes[0]?.providerType ?? '')
      ))
    } catch (error) {
      setProviderAccountsError(error instanceof Error ? error.message : 'Couldn’t load provider accounts.')
    } finally {
      setProviderAccountsLoading(false)
    }
  }, [refreshProviderSnapshot, token])

  useEffect(() => {
    const pending = pendingProviderAccount
    if (!pending) return
    const exactElement = providerAccountRefs.current.get(
      providerAccountRowKey(pending.nodeId, pending.accountId),
    )
    const candidates = [...providerAccountRefs.current.entries()].filter(([key, element]) => (
      key.startsWith(`${pending.nodeId}:`)
      && element.dataset.providerAccountType === pending.providerType
    ))
    const element = exactElement
      ?? candidates.find(([, candidate]) => candidate.dataset.providerAccountLabel === pending.label)?.[1]
      ?? (candidates.length === 1 ? candidates[0]?.[1] : undefined)
    if (element) {
      setPendingProviderAccount(null)
      element.scrollIntoView({ behavior: scrollBehavior(), block: 'center' })
      element.focus({ preventScroll: true })
      return
    }
    const timer = window.setTimeout(() => {
      setPendingProviderAccount((current) => current === pending ? null : current)
    }, 2000)
    return () => window.clearTimeout(timer)
  }, [activeTab, pendingProviderAccount, providerAccounts, remoteProviderNodes])

  useEffect(() => {
    void loadProviderAccounts()
  }, [loadProviderAccounts])

  useEffect(() => {
    if (newProviderAccountNodeId === "gateway") return
    const selectedNode = remoteProviderNodes.find((node) => node.nodeId === newProviderAccountNodeId)
    if (!selectedNode?.availableProviderTypes?.includes(newProviderAccountType)) {
      setNewProviderAccountNodeId("gateway")
    }
  }, [newProviderAccountNodeId, newProviderAccountType, remoteProviderNodes])

  const selectedProviderAccountType = providerAccountTypes.find((type) => type.providerType === newProviderAccountType)

  const handleCreateProviderAccount = async () => {
    const label = newProviderAccountLabel.trim()
    const accountType = selectedProviderAccountType
    const targetNodeId = newProviderAccountNodeId
    if (!label || !accountType) return
    setProviderAccountMutationBusy(true)
    setError(null)
    setStatus(null)
    try {
      const account = await agentsApi.createProviderAccount(accountType.providerType, label, targetNodeId)
      setNewProviderAccountLabel('')
      const targetName = targetNodeId === "gateway"
        ? "Gateway"
        : (remoteProviderNodes.find((node) => node.nodeId === targetNodeId)?.nodeName ?? targetNodeId)
      setStatus(`${accountType.name} account “${label}” created on ${targetName}. Sign in on its account row.`)
      await loadProviderAccounts()
      setPendingProviderAccount({
        nodeId: account.nodeId || targetNodeId,
        accountId: account.id,
        providerType: account.providerType,
        label: account.label || label,
      })
    } catch (err) {
      setPendingProviderAccount(null)
      setError(err instanceof Error ? err.message : `Failed to create ${accountType.name} account.`)
    } finally {
      setProviderAccountMutationBusy(false)
    }
  }

  const handleDeleteProviderAccount = async (account: ProviderAccount) => {
    setProviderAccountMutationBusy(true)
    setError(null)
    try {
      await agentsApi.deleteProviderAccount(account.id)
      setStatus(`Provider account “${account.label}” removed.`)
      await loadProviderAccounts()
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Failed to remove provider account.')
    } finally {
      setProviderAccountMutationBusy(false)
    }
  }

  const handleProviderLogout = async (providerId: ProviderId) => {
    const configuredAccount = configuredProviderAccounts.find((account) => account.id === providerId)
    const label = providerAccounts.find((provider) => provider.id === providerId)?.name
      ?? (configuredAccount ? `${formatProviderLabel(configuredAccount.providerType)} — ${configuredAccount.label}` : undefined)
      ?? formatProviderLabel(providerId)
    setProviderLogoutBusy(providerId)
    setError(null)
    setStatus(null)
    try {
      const result = await agentsApi.logoutProvider(providerId)
      setStatus(result.message || `${label} logout completed.`)
      await loadProviderAccounts()
    } catch (err) {
      setError(err instanceof Error ? err.message : `Failed to log out from ${label}.`)
    } finally {
      setProviderLogoutBusy(null)
    }
  }

  const handleProviderLogin = async (providerId: ProviderId) => {
    const configuredAccount = configuredProviderAccounts.find((account) => account.id === providerId)
    const label = providerAccounts.find((provider) => provider.id === providerId)?.name
      ?? (configuredAccount ? `${formatProviderLabel(configuredAccount.providerType)} — ${configuredAccount.label}` : undefined)
      ?? formatProviderLabel(providerId)
    let loginWindow: Window | null = null
    try {
      if (configuredAccount?.providerType !== 'opencode' && providerId !== 'opencode') {
        loginWindow = window.open('about:blank', '_blank')
      }
    } catch {
      loginWindow = null
    }
    // Never leave the popup blank while we wait for the device-code request.
    if (loginWindow && !loginWindow.closed) renderLoginWindowPlaceholder(loginWindow, label)
    setProviderLoginBusy(providerId)
    setError(null)
    setStatus(null)
    setProviderLoginInstructions(null)
    setProviderLoginCode('')
    try {
      const result = await agentsApi.startProviderLogin(providerId)
      if (result.terminalId) {
        loginWindow?.close()
        setTerminalLogin({ providerId, label, terminalId: result.terminalId })
        return
      }
      const copied = result.userCode
        ? await copyTextToClipboard(result.userCode, loginWindow && !loginWindow.closed ? loginWindow : window)
        : false
      if (result.verificationUri) {
        if (loginWindow) loginWindow.location.href = result.verificationUri
        else window.open(result.verificationUri, '_blank', 'noopener,noreferrer')
      } else {
        loginWindow?.close()
      }
      setProviderLoginInstructions({
        providerId,
        message: result.userCode
          ? `${label} device code ${copied ? 'copied to clipboard.' : 'is ready to copy.'}`
          : result.requiresCodeInput
            ? (result.inputPrompt ?? `Enter the authorization code from your browser to complete ${label} login.`)
            : result.message,
        userCode: result.userCode,
        verificationUri: result.verificationUri,
        requiresCodeInput: result.requiresCodeInput,
        copied,
        waitingForCompletion: true,
      })
      await loadProviderAccounts()
    } catch (err) {
      loginWindow?.close()
      setError(err instanceof Error ? err.message : `Failed to start ${label} login.`)
    } finally {
      setProviderLoginBusy(null)
    }
  }

  const handleProviderLoginCode = async (providerId: ProviderId) => {
    const code = providerLoginCode.trim()
    if (!code) return
    setProviderLoginBusy(providerId)
    setError(null)
    try {
      await agentsApi.sendProviderLoginInput(providerId, code)
      setProviderLoginCode('')
      setStatus('Authorization code sent. Completing login…')
      await loadProviderAccounts()
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Failed to send the authorization code.')
    } finally {
      setProviderLoginBusy(null)
    }
  }

  const pendingLoginProviderId = providerLoginInstructions?.waitingForCompletion
    ? providerLoginInstructions.providerId
    : null
  const pendingLoginProviderLabel = pendingLoginProviderId
    ? (providerAccounts.find((provider) => provider.id === pendingLoginProviderId)?.name
      ?? configuredProviderAccounts.find((account) => account.id === pendingLoginProviderId)?.label
      ?? pendingLoginProviderId)
    : null

  useEffect(() => {
    if (!pendingLoginProviderId || !pendingLoginProviderLabel) return

    let stopped = false

    // Safety net so an abandoned device/browser flow cannot leave the card
    // spinning forever: after the window elapses, report the timeout and invite a retry.
    const timeout = window.setTimeout(() => {
      if (stopped) return
      stopped = true
      setProviderLoginInstructions((previous) => (
        previous && previous.providerId === pendingLoginProviderId
          ? {
              ...previous,
              waitingForCompletion: false,
              message: `Finishing ${pendingLoginProviderLabel} login timed out. Complete the browser step, then choose Log in to try again.`,
            }
          : previous
      ))
    }, PROVIDER_LOGIN_TIMEOUT_MS)

    async function checkAuthStatus() {
      try {
        const authStatus = await agentsApi.getProviderAuthStatus(pendingLoginProviderId!)
        if (stopped) return
        if (authStatus.loginError) {
          stopped = true
          window.clearTimeout(timeout)
          setProviderLoginInstructions(null)
          setError(authStatus.loginError)
          return
        }
        if (authStatus.authenticated !== true) return
        stopped = true
        window.clearTimeout(timeout)
        setProviderLoginInstructions(null)
        setStatus(`${pendingLoginProviderLabel} is logged in.`)
        await loadProviderAccounts()
      } catch {}
    }

    const unsubscribe = subscribeGatewayRefresh(['provider.auth.changed'], checkAuthStatus, ({ payload }) =>
      (payload as { providerId?: string } | undefined)?.providerId === pendingLoginProviderId)
    void checkAuthStatus()
    return () => {
      unsubscribe()
      stopped = true
      window.clearTimeout(timeout)
    }
  }, [loadProviderAccounts, pendingLoginProviderId, pendingLoginProviderLabel])

  const handleDiscard = useCallback(() => {
    setDraft(apiKeys)
    setMaxRoundsDraft(apiKeys['JAIT_MAX_ROUNDS'] ?? '')
    setBackendInstancesDraft(getBackendInstanceDrafts(apiKeys, jaitBackend))
    setBackendTestResults({})
    setStatus(null)
    setError(null)
  }, [apiKeys, jaitBackend])

  // Fetch which fields have env values on mount
  useEffect(() => {
    if (!token) return
    let cancelled = false
    ;(async () => {
      try {
        const res = await fetch(`${API_URL}/api/auth/settings/env-status`, {
          headers: { Authorization: `Bearer ${token}` },
        })
        if (res.ok && !cancelled) {
          const data = (await res.json()) as { env_set: Record<string, boolean> }
          setEnvSet(data.env_set)
        }
      } catch {
        // silently ignore — badges will just not show env status
      }
    })()
    return () => { cancelled = true }
  }, [token])

  /**
   * Probe the OmniRoute router via the gateway. Sends the *draft* values so the
   * user can verify a base URL before committing it — the whole point is to find
   * out whether it works, which is awkward if you must save a wrong value first.
   */
  const handleTestOmniRoute = useCallback(async () => {
    setOmniRouteTesting(true)
    setOmniRouteResult(null)
    try {
      const res = await fetch(`${API_URL}/api/providers/omniroute/test`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json', Authorization: `Bearer ${token}` },
        body: JSON.stringify({
          base_url: draft.OMNIROUTE_BASE_URL ?? '',
          api_key: draft.OMNIROUTE_API_KEY ?? '',
        }),
      })
      const data = (await res.json()) as {
        ok?: boolean
        error?: string
        modelCount?: number
        latencyMs?: number
        sampleModels?: string[]
        authenticated?: boolean
      }
      if (data.ok) {
        const sample = data.sampleModels?.length ? ` (e.g. ${data.sampleModels.join(', ')})` : ''
        const auth = data.authenticated ? 'with API key' : 'keyless'
        setOmniRouteResult({
          ok: true,
          message: `Reachable in ${data.latencyMs}ms — ${data.modelCount} models, ${auth}${sample}`,
        })
      } else {
        setOmniRouteResult({ ok: false, message: data.error ?? 'Connection failed' })
      }
    } catch (err) {
      setOmniRouteResult({ ok: false, message: err instanceof Error ? err.message : 'Connection failed' })
    } finally {
      setOmniRouteTesting(false)
    }
  }, [token, draft.OMNIROUTE_BASE_URL, draft.OMNIROUTE_API_KEY])

  const [resettingModels, setResettingModels] = useState(false)
  const [resetMsg, setResetMsg] = useState<string | null>(null)

  // Drop the cached model catalogues (gateway + browser) so the provider picker
  // shows the *current* models instead of a stale snapshot. `resetModelFetcherCaches`
  // on the gateway resets every backend (OpenAI, Ollama, OpenRouter, OmniRoute, …).
  const handleResetProviderModels = useCallback(async () => {
    setResettingModels(true)
    setResetMsg(null)
    try {
      const res = await fetch(`${API_URL}/api/providers/models/reset`, {
        method: 'POST',
        headers: { Authorization: `Bearer ${token}` },
      })
      if (!res.ok) throw new Error(`Reset failed (HTTP ${res.status})`)
      agentsApi.resetProviderModels()
      setResetMsg('Model cache cleared. The picker will reload fresh models on next open.')
    } catch (err) {
      setResetMsg(`Failed to reset: ${err instanceof Error ? err.message : 'unknown error'}`)
    } finally {
      setResettingModels(false)
    }
  }, [token])

  const toggleVisibility = useCallback((field: string) => {
    setVisible((prev) => ({ ...prev, [field]: !prev[field] }))
  }, [])

  const handleSave = async () => {
    setSaving(true)
    setError(null)
    setStatus(null)
    try {
      const next = mergeApiSettingsDraft(apiKeys, draft)
      if (backendInstancesDirty) {
        const instances: JaitBackendInstanceConfig[] = backendInstancesDraft
          .filter((instance): instance is BackendInstanceDraft & { type: JaitBackend } => instance.type !== '')
          .map((instance) => ({
          id: instance.id,
          type: instance.type,
          name: instance.name.trim(),
          baseUrl: instance.baseUrl.trim(),
          ...(instance.apiKey.trim() ? { apiKey: instance.apiKey.trim() } : {}),
          ...(instance.model.trim() ? { model: instance.model.trim() } : {}),
          ...(instance.type === 'ollama' && instance.numCtx.trim()
            ? { numCtx: Number(instance.numCtx) }
            : {}),
        }))
        next.JAIT_BACKEND_INSTANCES = serializeJaitBackendInstances(instances)
      }
      await onSaveApiKeys(next)
      setStatus('Settings saved.')
    } catch (err) {
      setError(settingsSaveErrorMessage(err))
    } finally {
      setSaving(false)
    }
  }

  const handleClearArchive = async () => {
    setClearing(true)
    setError(null)
    setStatus(null)
    try {
      const removed = await onClearArchive()
      setStatus(`Cleared ${removed} archived session(s).`)
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Failed to clear archive')
    } finally {
      setClearing(false)
    }
  }

  const handleClearArchivedProjects = async () => {
    setClearingProjects(true)
    setError(null)
    setStatus(null)
    try {
      const removed = await onClearArchivedProjects()
      setArchivedProjects([])
      setStatus(`Cleared ${removed} archived project(s).`)
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Failed to clear archived projects')
    } finally {
      setClearingProjects(false)
    }
  }

  const loadArchivedProjects = useCallback(async () => {
    setLoadingArchived(true)
    try {
      const list = await onFetchArchivedProjects()
      setArchivedProjects(list)
    } finally {
      setLoadingArchived(false)
    }
  }, [onFetchArchivedProjects])

  const handleRestoreProject = async (projectId: string) => {
    setRestoringId(projectId)
    try {
      const ok = await onRestoreProject(projectId)
      if (ok) {
        setArchivedProjects((prev) => prev.filter((w) => w.id !== projectId))
        setStatus('Project restored.')
      } else {
        setError('Failed to restore project.')
      }
    } catch {
      setError('Failed to restore project.')
    } finally {
      setRestoringId(null)
    }
  }

  const handleThemeImport = useCallback(async (event: React.ChangeEvent<HTMLInputElement>) => {
    const file = event.target.files?.[0]
    event.target.value = ''
    if (!file) return
    setError(null)
    setStatus(null)
    try {
      const imported = importVsCodeThemeFromText(file.name, await file.text())
      setStatus(
        imported.hasInclude
          ? `Imported theme "${imported.name}". Relative "include" files are not resolved yet.`
          : `Imported theme "${imported.name}".`,
      )
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Failed to import theme')
    }
  }, [])

  function renderSourceBadge(field: FieldName) {
    const userHasValue = !!(draft[field]?.trim())
    const envHasValue = !!envSet[field]

    if (userHasValue) {
      return <Badge variant="default" className="text-2xs px-1.5 py-0">user</Badge>
    }
    if (envHasValue) {
      return <Badge variant="success" className="text-2xs px-1.5 py-0">.env</Badge>
    }
    return <Badge variant="outline" className="text-2xs px-1.5 py-0 text-muted-foreground">empty</Badge>
  }

  const searchQuery = search.trim().toLowerCase()
  const matchesSearch = (...terms: Array<string | undefined | null>) => (
    !searchQuery || terms.some((term) => term?.toLowerCase().includes(searchQuery))
  )
  const highlight = (text: string) => (
    <span dangerouslySetInnerHTML={{ __html: highlightSearchMatchHtml(text, search) }} />
  )

  const showUpdateSection = matchesSearch(
    'software update version gateway desktop release download install',
    updateInfo?.currentVersion,
    updateInfo?.latestVersion,
    appVersion,
  )
  const showAndroidDownloadSection = platform === 'web' && matchesSearch('android app phone mobile download install apk')
  const androidPackageUnavailable = platform === 'capacitor'
    && !!updateInfo?.latestVersion
    && updateInfo.latestVersion !== updateInfo.currentVersion
    && !updateInfo.downloadUrl
  const showDesktopSection = platform === 'desktop' && matchesSearch(
    'desktop tray close window quit minimize app',
    appVersion,
  )
  const wearWatches = Array.isArray(wearStatus?.watches) ? wearStatus.watches : []
  const showWatchSection = platform === 'capacitor' && matchesSearch(
    'watch wear os companion connected paired update apk transfer channel',
    ...wearWatches.map((watch) => watch.name),
  )
  const showGatewaySection = platform !== 'web' && matchesSearch(
    'gateway connection url domain ip server host network',
    getApiUrl(),
  )
  const showArchiveSection = matchesSearch(
    'session archive archived clear delete messages history',
  )
  const showProjectArchiveSection = matchesSearch(
    'project archive archived clear delete projects remove',
  )
  const showJaitBackendSection = matchesSearch(
    'jait backend provider openai openrouter ollama instances model api llm context max rounds agent tool calls loop iterations',
    jaitBackend,
  )
  const showProviderAccountsSection = matchesSearch(
    'provider accounts login logout codex claude gemini opencode copilot authentication',
    ...providerAccounts.map((provider) => `${provider.name} ${provider.auth?.detail ?? ''}`),
  )
  const showVoiceSection = matchesSearch(
    'voice realtime model openai realtime 2.1 mini speaking voice microphone speech to text stt dictation transcription wake word faster whisper wyoming home assistant elevenlabs scribe recognition hint',
    sttProvider,
    draft.OPENAI_REALTIME_MODEL,
    draft.OPENAI_REALTIME_VOICE,
  )
  const showMeetingSection = matchesSearch('Meeting recording', 'Parakeet', 'Memory')
  const filteredApiFields = API_KEY_FIELDS.filter((field) => matchesSearch(
    field,
    field.replaceAll('_', ' '),
    API_FIELD_GROUPS.find(group => group.fields.includes(field))?.label,
    draft[field],
  ))
  const showToolsSection = matchesSearch(
    'tools permissions mcp core standard external toggle meta terminal filesystem os agent browser web surfaces scheduler memory voice screen gateway',
  )
  const showToolApprovalsSection = matchesSearch('tools permissions saved tool approvals approve forever always allow home assistant')
  const showActivitySection = matchesSearch(
    'activity recent messages terminal sessions feed history',
  )
  const showExtensionsSection = matchesSearch(
    'extensions plugins store install uninstall enable disable',
  )
  const showSkillsSection = matchesSearch(
    'skills instructions prompts specialized workflows SKILL.md',
  )
  const showChannelsSection = matchesSearch(
    'connectors channels telegram bot botfather token whatsapp teams messaging connect link pair qr inbound outbound',
  )
  const showThemeSection = matchesSearch(...getVsCodeThemeSearchTerms(), 'import json token colors workbench sidebar tabs')
  const showAndroidPermissionsSection = hasAndroidPermissions() && matchesSearch(
    'android permissions microphone notifications calendar display over other apps full-screen alarms reminders install updates',
  )
  const showChatAccessSection = matchesSearch('default chat access mode full access supervised approvals runtime new chat')
  const showAgentSandboxSection = matchesSearch(
    'agent shell sandbox docker podman container isolation security default run commands',
  )
  const showChatBehaviorSection = matchesSearch(
    'chat streaming behavior default action steer queue thread interrupt while agent running busy message submit enter',
  )

  // Whether a tab currently shows any matching content for the active search query.
  // Tabs that never filter (email, shortcuts, usage, nodes, changelog) always count as a match
  // so they stay reachable and never hijack an active search.
  const tabHasMatch = (tab: SettingsTab): boolean => {
    switch (tab) {
      case 'browser':
        return matchesSearch('Browser profiles', 'Chromium Chrome extensions Bitwarden passkeys Teams agents private setup')
      case 'general':
        return showAndroidPermissionsSection || showAndroidDownloadSection || showUpdateSection || showWatchSection || showThemeSection || showDesktopSection || showGatewaySection || showArchiveSection || showProjectArchiveSection || showChatAccessSection || showAgentSandboxSection || showChatBehaviorSection
      case 'voice':
        return showVoiceSection || showMeetingSection
      case 'api':
        return filteredApiFields.length > 0 || showJaitBackendSection || showProviderAccountsSection
      case 'tools':
        return showToolsSection || showToolApprovalsSection
      case 'extensions':
        return showExtensionsSection
      case 'skills':
        return showSkillsSection
      case 'channels':
        return showChannelsSection
      case 'activity':
        return showActivitySection
      default:
        return true
    }
  }

  // When the user searches, jump to the first tab that has matching content so the
  // top-level search box actually finds results across the settings pages.
  useEffect(() => {
    if (!searchQuery || linkedTabRef.current) return
    if (tabHasMatch(activeTab)) return
    const next = (Object.keys(SETTINGS_TAB_LABELS) as SettingsTab[]).find((t) => tabHasMatch(t))
    if (next && next !== activeTab) setActiveTab(next)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [searchQuery, activeTab])

const providerAccountsCard = (
  <Card className="space-y-4 p-5 [container-type:inline-size]">
    <div className="grid grid-cols-[minmax(0,1fr)_auto] items-center gap-x-3 gap-y-1">
      <h2 className="text-base font-medium">{highlight('Provider accounts')}</h2>
      <Button variant="outline" size="sm" className="[@media(pointer:coarse)]:h-11" onClick={() => { void loadProviderAccounts() }} disabled={providerAccountsLoading}>
        {providerAccountsLoading ? <Loader2 aria-hidden className="mr-1.5 size-icon-md animate-spin" /> : <RefreshCw aria-hidden className="mr-1.5 size-icon-md" />}
        Refresh
      </Button>
      <p className="col-span-full text-sm text-muted-foreground">
        Provider accounts are tied to the device where their CLI login exists. Other devices cannot use them.
      </p>
    </div>
    <div
      role="group"
      aria-label="Add provider account"
      className="grid grid-cols-1 gap-2 rounded-lg border ui-inset-surface p-3 [@container_(min-width:22rem)]:grid-cols-2 [@container_(min-width:40rem)]:grid-cols-[repeat(3,minmax(0,1fr))_auto]"
    >
      <Select value={newProviderAccountType} onValueChange={setNewProviderAccountType}>
        <SelectTrigger aria-label="Provider account type" className="min-w-0 [@media(pointer:coarse)]:h-11">
          <SelectValue placeholder="Choose provider" />
        </SelectTrigger>
        <SelectContent>
          {providerAccountTypes.map((type) => (
            <SelectItem key={type.providerType} value={type.providerType}>
              {type.name}{type.version ? ` ${type.version}` : ''}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
      <Select value={newProviderAccountNodeId} onValueChange={setNewProviderAccountNodeId}>
        <SelectTrigger aria-label="Provider account device" className="min-w-0 [@media(pointer:coarse)]:h-11">
          <SelectValue placeholder="Choose device" />
        </SelectTrigger>
        <SelectContent>
          <SelectItem value="gateway">Gateway</SelectItem>
          {remoteProviderNodes.map((node) => {
            const supported = node.availableProviderTypes?.includes(newProviderAccountType) ?? false
            return <SelectItem key={node.nodeId} value={node.nodeId} disabled={!supported}>{node.nodeName}{supported ? "" : " (provider unavailable)"}</SelectItem>
          })}
        </SelectContent>
      </Select>
      <Input
        ignorePasswordManagers
        value={newProviderAccountLabel}
        onChange={(event) => setNewProviderAccountLabel(event.target.value)}
        aria-label="Account label"
        className="min-w-0 [@media(pointer:coarse)]:h-11"
        placeholder="Account label, e.g. Work"
        maxLength={80}
        onKeyDown={(event) => { if (event.key === 'Enter' && !providerAccountMutationBusy) void handleCreateProviderAccount() }}
      />
      <Button
        className="h-10 sm:h-10 [@media(pointer:coarse)]:h-11"
        onClick={() => { void handleCreateProviderAccount() }}
        disabled={!newProviderAccountType || !newProviderAccountLabel.trim() || providerAccountMutationBusy}
      >
        {providerAccountMutationBusy ? <Loader2 aria-hidden className="mr-1.5 size-icon-md animate-spin" /> : <Plus aria-hidden className="mr-1.5 size-icon-md" />}
        Add account
      </Button>
      {selectedProviderAccountType && (
        <p className="col-span-full text-xs text-muted-foreground">
          {selectedProviderAccountType.description}
          {selectedProviderAccountType.distribution
            ? ` Installs on first use via ${selectedProviderAccountType.distribution}.`
            : ''}
        </p>
      )}
    </div>
    <div className="space-y-2">
      {(providerAccountsError || providerSnapshotError || (providerAccountsLoading && providerAccounts.length === 0)) && (
        <LoadingState
          label="Loading provider accounts…"
          error={providerAccountsError || (providerSnapshotError ? 'Couldn’t check providers.' : null)}
          retrying={providerAccountsLoading && Boolean(providerAccountsError || providerSnapshotError)}
          onRetry={() => { void loadProviderAccounts() }}
        />
      )}
      {providerAccounts.length === 0 && remoteProviderNodes.every((node) => (node.providerStatuses?.length ?? node.providers.length) === 0) && !providerAccountsLoading && !providerAccountsError && !providerSnapshotError ? (
        <p className="text-sm text-muted-foreground">No provider account actions are available on this gateway.</p>
      ) : providerAccounts.map((provider) => {
        const auth = provider.auth
        const providerId = provider.id
        const isSignedIn = auth?.authenticated === true
        const isKnownSignedOut = auth?.authenticated === false
        const logoutBusy = providerLogoutBusy === providerId
        const loginBusy = providerLoginBusy === providerId
        const busy = logoutBusy || loginBusy
        const loginInstructions = providerLoginInstructions?.providerId === providerId ? providerLoginInstructions : null
        const configuredAccount = configuredProviderAccounts.find((account) => (
          account.id === providerId && (account.nodeId || 'gateway') === 'gateway'
        ))
        const isOpenCode = configuredAccount?.providerType === 'opencode'
        const rowKey = providerAccountRowKey('gateway', provider.id)
        return (
          <div
            key={rowKey}
            ref={(element) => {
              if (element) providerAccountRefs.current.set(rowKey, element)
              else providerAccountRefs.current.delete(rowKey)
            }}
            data-provider-account-id={provider.id}
            data-provider-account-node-id="gateway"
            data-provider-account-type={provider.providerType ?? providerId}
            data-provider-account-label={configuredAccount?.label ?? ''}
            tabIndex={-1}
            className="flex flex-wrap items-center justify-between gap-3 rounded-lg border px-3 py-3 focus-visible:ring-2 focus-visible:ring-ring"
          >
            <div className="min-w-0 flex-[1_1_15rem] [overflow-wrap:anywhere]">
              <div className="flex flex-wrap items-center gap-2">
                <p className="text-sm font-medium">{provider.name || formatProviderLabel(provider.providerType ?? providerId)}</p>
                <Badge variant={isSignedIn ? 'success' : 'outline'} className="text-2xs">
                  {isSignedIn ? 'signed in' : auth?.authenticated === false ? 'signed out' : 'unknown'}
                </Badge>
                <Badge variant="outline" className="text-2xs">Gateway</Badge>
              </div>
              {isSignedIn && auth?.username && (
                <p className="mt-1 text-xs text-muted-foreground">Signed in as {auth.username}</p>
              )}
              {(provider.unavailableReason || auth?.detail) && (
                <p className="mt-1 text-xs text-muted-foreground">{provider.unavailableReason ?? auth?.detail}</p>
              )}
              {isOpenCode && <OpenCodeGoConnection accountId={providerId} onConnected={loadProviderAccounts} />}
              {loginInstructions && (
                <div className="mt-2 space-y-2 rounded-md border border-primary/20 bg-primary/5 p-2 text-xs text-muted-foreground">
                  <p>{loginInstructions.message}</p>
                  {loginInstructions.userCode && (
                    <div className="flex items-center gap-2">
                      <code className="min-w-0 flex-1 rounded bg-background px-2 py-1 font-mono text-foreground [overflow-wrap:anywhere]">{loginInstructions.userCode}</code>
                      <Button
                        variant="outline"
                        size="sm"
                        onClick={() => {
                          void copyTextToClipboard(loginInstructions.userCode!).then((copied) => {
                            setProviderLoginInstructions((current) => (
                              current?.providerId === providerId ? { ...current, copied } : current
                            ))
                          })
                        }}
                      >
                        <Copy className="mr-1.5 h-3.5 w-3.5" />
                        {loginInstructions.copied ? 'Copied' : 'Copy'}
                      </Button>
                    </div>
                  )}
                  {loginInstructions.waitingForCompletion && (
                    <div className="flex items-center gap-1.5 text-muted-foreground">
                      <Loader2 className="h-3.5 w-3.5 animate-spin" />
                      Waiting for login completion…
                    </div>
                  )}
                  {loginInstructions.verificationUri && (
                    <a className="inline-flex items-center gap-1 text-primary underline-offset-2 hover:underline" href={loginInstructions.verificationUri} target="_blank" rel="noreferrer">
                      <ExternalLink className="h-3.5 w-3.5" />
                      Open login page
                    </a>
                  )}
                  {loginInstructions.requiresCodeInput && (
                    <div className="flex gap-2">
                      <Input ignorePasswordManagers value={providerLoginCode} onChange={(event) => setProviderLoginCode(event.target.value)} placeholder="Authorization code" onKeyDown={(event) => { if (event.key === 'Enter') void handleProviderLoginCode(providerId) }} />
                      <Button variant="outline" size="sm" onClick={() => { void handleProviderLoginCode(providerId) }} disabled={!providerLoginCode.trim() || busy}>Submit</Button>
                    </div>
                  )}
                </div>
              )}
            </div>
            <div className="flex max-w-full flex-wrap items-center gap-2">
              {!isOpenCode && shouldShowProviderLoginAction(auth, providerSnapshotLoading || providerAccountsLoading) && (
                <Button className="[@media(pointer:coarse)]:h-11" variant="outline" size="sm" onClick={() => { void handleProviderLogin(providerId) }} disabled={busy || providerLogoutBusy !== null}>
                  {loginBusy ? <Loader2 className="mr-1.5 h-3.5 w-3.5 animate-spin" /> : <LogIn className="mr-1.5 h-3.5 w-3.5" />}
                  Login
                </Button>
              )}
              {auth?.logout && (
                <Button className="[@media(pointer:coarse)]:h-11" variant="outline" size="sm" onClick={() => { void handleProviderLogout(providerId) }} disabled={busy || providerLoginBusy !== null || isKnownSignedOut}>
                  {logoutBusy ? <Loader2 className="mr-1.5 h-3.5 w-3.5 animate-spin" /> : <LogOut className="mr-1.5 h-3.5 w-3.5" />}
                  Logout
                </Button>
              )}
              {configuredAccount && (
                <Button
                  variant="outline"
                  size="icon"
                  aria-label={`Remove ${configuredAccount.label}`}
                  disabled={busy || providerAccountMutationBusy}
                  onClick={async () => {
                    if (await confirm({ title: `Remove “${configuredAccount.label}”?`, description: 'Its local credentials will be removed.', confirmLabel: 'Remove', variant: 'destructive' })) {
                      void handleDeleteProviderAccount(configuredAccount)
                    }
                  }}
                >
                  <Trash2 className="h-3.5 w-3.5" />
                </Button>
              )}
            </div>
          </div>
        )
      })}
      {remoteProviderNodes.flatMap((node) => (
        (node.providerStatuses ?? node.providers.map((id) => ({ id, providerType: id, name: undefined, installed: true, authenticated: null, detail: undefined })))
          .map((provider) => ({ node, provider }))
      )).map(({ node, provider }) => {
        const isSignedIn = provider.authenticated === true
        const providerType = provider.providerType ?? provider.id
        const configuredAccount = findRemoteProviderAccount(
          configuredProviderAccounts,
          node.nodeId,
          provider.id,
          providerType,
        )
        const rowId = configuredAccount?.id ?? provider.id
        const rowKey = providerAccountRowKey(node.nodeId, rowId)
        const loginBusy = providerLoginBusy === provider.id
        const logoutBusy = providerLogoutBusy === provider.id
        const busy = loginBusy || logoutBusy
        const loginInstructions = providerLoginInstructions?.providerId === provider.id ? providerLoginInstructions : null
        return (
          <div
            key={`${node.nodeId}:${provider.id}`}
            ref={(element) => {
              if (element) providerAccountRefs.current.set(rowKey, element)
              else providerAccountRefs.current.delete(rowKey)
            }}
            data-provider-account-id={rowId}
            data-provider-account-status-id={provider.id}
            data-provider-account-node-id={node.nodeId}
            data-provider-account-type={providerType}
            data-provider-account-label={configuredAccount?.label ?? ''}
            tabIndex={-1}
            className="flex flex-wrap items-center justify-between gap-3 rounded-lg border px-3 py-3 focus-visible:ring-2 focus-visible:ring-ring"
          >
            <div className="min-w-0 flex-[1_1_15rem] [overflow-wrap:anywhere]">
              <div className="flex flex-wrap items-center gap-2">
                <p className="text-sm font-medium">{provider.name ?? formatProviderLabel(provider.providerType ?? provider.id)}</p>
                <Badge variant={isSignedIn ? 'success' : 'outline'} className="text-2xs">
                  {isSignedIn ? 'signed in' : provider.authenticated === false ? 'signed out' : 'unknown'}
                </Badge>
                <Badge variant="outline" className="max-w-full break-all text-2xs">{node.nodeName}</Badge>
              </div>
              <p className="mt-1 text-xs text-muted-foreground">
                {provider.detail ?? `Available only for projects on this ${node.platform} device.`}
              </p>
              {loginInstructions && (
                <div className="mt-2 space-y-2 rounded-md border border-primary/20 bg-primary/5 p-2 text-xs text-muted-foreground">
                  <p>{loginInstructions.message}</p>
                  {loginInstructions.userCode && <code className="block rounded bg-background px-2 py-1 font-mono text-foreground [overflow-wrap:anywhere]">{loginInstructions.userCode}</code>}
                  {loginInstructions.verificationUri && (
                    <a className="inline-flex items-center gap-1 text-primary underline-offset-2 hover:underline" href={loginInstructions.verificationUri} target="_blank" rel="noreferrer">
                      <ExternalLink className="h-3.5 w-3.5" /> Open login page
                    </a>
                  )}
                  {loginInstructions.requiresCodeInput && (
                    <div className="flex gap-2">
                      <Input ignorePasswordManagers value={providerLoginCode} onChange={(event) => setProviderLoginCode(event.target.value)} placeholder="Authorization code" onKeyDown={(event) => { if (event.key === "Enter") void handleProviderLoginCode(provider.id) }} />
                      <Button variant="outline" size="sm" onClick={() => { void handleProviderLoginCode(provider.id) }} disabled={!providerLoginCode.trim() || busy}>Submit</Button>
                    </div>
                  )}
                  {loginInstructions.waitingForCompletion && <div className="flex items-center gap-1.5"><Loader2 className="h-3.5 w-3.5 animate-spin" /> Waiting for login completion…</div>}
                </div>
              )}
            </div>
            <div className="flex max-w-full flex-wrap items-center gap-2">
              {!isSignedIn && (
                <Button className="[@media(pointer:coarse)]:h-11" variant="outline" size="sm" onClick={() => { void handleProviderLogin(provider.id) }} disabled={busy}>
                  {loginBusy ? <Loader2 className="mr-1.5 h-3.5 w-3.5 animate-spin" /> : <LogIn className="mr-1.5 h-3.5 w-3.5" />}
                  Login
                </Button>
              )}
              {isSignedIn && (
                <Button className="[@media(pointer:coarse)]:h-11" variant="outline" size="sm" onClick={() => { void handleProviderLogout(provider.id) }} disabled={busy}>
                  {logoutBusy ? <Loader2 className="mr-1.5 h-3.5 w-3.5 animate-spin" /> : <LogOut className="mr-1.5 h-3.5 w-3.5" />}
                  Logout
                </Button>
              )}
              {configuredAccount && (
                <Button variant="outline" size="icon" aria-label={`Remove ${configuredAccount.label}`} disabled={busy || providerAccountMutationBusy} onClick={async () => {
                  if (await confirm({ title: `Remove “${configuredAccount.label}”?`, description: `Its credentials will be removed from ${node.nodeName}.`, confirmLabel: 'Remove', variant: 'destructive' })) void handleDeleteProviderAccount(configuredAccount)
                }}>
                  <Trash2 className="h-3.5 w-3.5" />
                </Button>
              )}
            </div>
          </div>
        )
      })}
    </div>
  </Card>
)

  const emptyState = (
    <Card className="p-5">
      <p className="text-sm text-muted-foreground">
        No settings match <span className="font-medium text-foreground">{search}</span>.
      </p>
    </Card>
  )

  const showApiFooter = activeTab === 'api' && (
    filteredApiFields.length > 0 || showJaitBackendSection || isDirty || Boolean(status) || Boolean(error)
  )
  const searchField = (className: string) => (
    <div className={cn('relative', className)}>
      <Search aria-hidden="true" className="pointer-events-none absolute left-3 top-1/2 size-icon-md -translate-y-1/2 text-muted-foreground" />
      <Input
        ignorePasswordManagers
        type="search"
        {...guideTarget('settings', 'search')}
        aria-label="Search settings"
        value={search}
        onChange={(event) => { linkedTabRef.current = null; setSearch(event.target.value) }}
        placeholder="Search settings..."
        className="pl-9 sm:h-8"
      />
    </div>
  )
  const settingsIdentity = (className?: string, compact = false) => (
    <div className={cn('min-w-0 flex-wrap items-center gap-x-3 gap-y-1', className)}>
      <h1 className="ui-workspace-heading">Settings</h1>
      <p className={cn('ui-meta min-w-0 [overflow-wrap:anywhere]', compact && 'hidden xl:block')}>
        Signed in as <span className="font-medium text-foreground">{username}</span>
      </p>
    </div>
  )

  return (
    <div ref={settingsRootRef} className="flex min-h-full w-full flex-col">
      {desktopHeaderTarget && createPortal(
        <div
          data-settings-desktop-header
          className="order-first mr-auto flex min-w-0 flex-1 items-center justify-end gap-3 px-4"
        >
          {settingsIdentity('hidden sm:flex', true)}
          {searchField('w-56 max-w-full shrink-0')}
        </div>,
        desktopHeaderTarget,
      )}
      <Tabs value={activeTab} onValueChange={(value) => setActiveTab(value as SettingsTab)} className="flex min-h-full flex-1 flex-col">
        {!desktopHeaderTarget && (
          <header data-settings-local-header className="ui-workspace-header">
            <div className="mx-auto flex w-full max-w-5xl flex-wrap items-center justify-between gap-x-4 gap-y-2 px-4 py-2 sm:px-6">
              {settingsIdentity('flex')}
              {searchField('w-full sm:max-w-xs')}
            </div>
          </header>
        )}

        <nav
          data-settings-header
          aria-label="Settings sections"
          className="sticky top-0 z-20 bg-background"
        >
          <div className="mx-auto w-full max-w-5xl px-4 py-2 sm:px-6">
            <TabsList
              ref={tabsListRef}
              aria-label="Settings tabs"
              className="settings-tab-strip flex h-auto w-full flex-nowrap justify-start gap-1 overflow-x-auto rounded-xl bg-muted/70 p-1 [@media(pointer:coarse)]:scrollbar-none"
            >
              <TabsTrigger {...guideTab('settings', 'general', setActiveTab)} className="shrink-0">General</TabsTrigger>
              <TabsTrigger {...guideTab('settings', 'voice', setActiveTab)} className="shrink-0">Voice</TabsTrigger>
              <TabsTrigger {...guideTab('settings', 'api', setActiveTab)} className="shrink-0">API</TabsTrigger>
              <TabsTrigger {...guideTab('settings', 'browser', setActiveTab)} className="shrink-0">Browser</TabsTrigger>
              <TabsTrigger {...guideTab('settings', 'tools', setActiveTab)} className="shrink-0">Tools</TabsTrigger>
              <TabsTrigger {...guideTab('settings', 'extensions', setActiveTab)} className="shrink-0">Extensions</TabsTrigger>
              <TabsTrigger {...guideTab('settings', 'skills', setActiveTab)} className="shrink-0">Skills</TabsTrigger>
              <TabsTrigger {...guideTab('settings', 'email', setActiveTab)} className="shrink-0">Mail & Calendar</TabsTrigger>
              <TabsTrigger {...guideTab('settings', 'channels', setActiveTab)} className="shrink-0">Channels</TabsTrigger>
              <TabsTrigger {...guideTab('settings', 'nodes', setActiveTab)} className="shrink-0">Nodes</TabsTrigger>
              <TabsTrigger {...guideTab('settings', 'shortcuts', setActiveTab)} className="shrink-0">Shortcuts</TabsTrigger>
              <TabsTrigger {...guideTab('settings', 'usage', setActiveTab)} className="shrink-0">Usage</TabsTrigger>
              <TabsTrigger {...guideTab('settings', 'activity', setActiveTab)} className="shrink-0">Activity</TabsTrigger>
              <TabsTrigger {...guideTab('settings', 'changelog', setActiveTab)} className="shrink-0">Changelog</TabsTrigger>
            </TabsList>
          </div>
        </nav>

        <div className="mx-auto w-full max-w-5xl flex-1 px-4 pt-2 pb-4 sm:px-6 sm:pt-2 sm:pb-6">
        <TabsContent value="browser"><BrowserSettings /></TabsContent>
        <TabsContent value="general" className="space-y-6">
          {showUpdateSection && (
            <Card className="space-y-4 p-5">
              <div>
                <h2 className="flex items-center gap-2 text-base font-medium">
                  <ArrowUpCircle className="h-4 w-4" />
                  {highlight('Software Update')}
                </h2>
                <p className="text-sm text-muted-foreground">
                  {updateInfo
                    ? <>{platform === 'capacitor' ? 'App' : 'Gateway'} <span className="font-mono font-medium text-foreground">v{updateInfo.currentVersion}</span></>
                    : 'Check for the latest Jait version.'}
                  {appVersion && (
                    <> &middot; Desktop app <span className="font-mono font-medium text-foreground">v{appVersion}</span></>
                  )}
                </p>
              </div>
              <div className="flex flex-wrap items-center gap-3">
                <Button variant="outline" size="sm" onClick={onCheckUpdate} disabled={updateChecking || updateApplying}>
                  {updateChecking ? <Loader2 className="mr-1.5 h-4 w-4 animate-spin" /> : null}
                  {updateChecking ? 'Checking...' : 'Check for updates'}
                </Button>
                {updateInfo?.hasUpdate && (
                  <PatchNotesTooltip
                    targetVersion={updateInfo.latestVersion}
                    notes={releases}
                    align="left"
                  >
                    {platform === 'web' ? (
                      <Button size="sm" onClick={onApplyUpdate} disabled={updateApplying}>
                        {updateApplying ? <Loader2 className="mr-1.5 h-4 w-4 animate-spin" /> : <Download className="mr-1.5 h-4 w-4" />}
                        {updateApplying ? 'Updating...' : `Update gateway to v${updateInfo.latestVersion}`}
                      </Button>
                    ) : (
                      <Button
                        size="sm"
                        onClick={onApplyUpdate}
                        disabled={updateApplying || (platform === 'capacitor' && !updateInfo.downloadUrl)}
                        className={desktopUpdateLabel ? 'disabled:opacity-100' : undefined}
                      >
                        {updateApplying ? <Loader2 className="mr-1.5 h-4 w-4 motion-safe:animate-spin" /> : <Download className="mr-1.5 h-4 w-4" />}
                        {updateApplying ? desktopUpdateLabel ?? 'Downloading...' : `Update to v${updateInfo.latestVersion}`}
                      </Button>
                    )}
                  </PatchNotesTooltip>
                )}
              </div>
              {updateInfo && !updateInfo.hasUpdate && !androidPackageUnavailable && (
                <p className="flex items-center gap-1.5 text-sm text-green-600 dark:text-green-400">
                  <CheckCircle2 className="h-3.5 w-3.5" />
                  You&apos;re on the latest version.
                </p>
              )}
              {updateInfo?.hasUpdate && (
                <p className="flex items-center gap-1.5 text-sm text-amber-600 dark:text-amber-400">
                  <AlertCircle className="h-3.5 w-3.5" />
                  Version {updateInfo.latestVersion} is available.
                </p>
              )}
              {androidPackageUnavailable && (
                <p className="flex items-center gap-1.5 text-sm text-amber-600 dark:text-amber-400">
                  <AlertCircle className="h-3.5 w-3.5" />
                  Version {updateInfo?.latestVersion} has no signed Android APK yet.
                </p>
              )}
            </Card>
          )}

          {showAndroidDownloadSection && (
            <Card className="space-y-4 p-5">
              <div>
                <h2 className="flex items-center gap-2 text-base font-medium">
                  <Smartphone className="size-4" aria-hidden="true" />
                  {highlight('Android app')}
                </h2>
                <p className="text-sm text-muted-foreground">
                  Download the APK, then open it on your Android device to install Jait.
                </p>
              </div>
              <AndroidAppDownload variant="outline" />
            </Card>
          )}

          {showWatchSection && (
            <Card className="space-y-4 p-5">
              <div>
                <h2 className="flex items-center gap-2 text-base font-medium">
                  <Watch className="h-4 w-4" />
                  {highlight('Wear OS Watch')}
                </h2>
                <p className="text-sm text-muted-foreground">
                  Update the Jait watch app from this phone over the Wear OS Data Layer.
                </p>
              </div>
              <div className="flex flex-wrap items-center gap-2">
                {wearStatusLoading && !wearStatus ? (
                  <Badge variant="outline"><Loader2 className="mr-1 h-3 w-3 animate-spin" />Checking...</Badge>
                ) : wearStatus?.connected ? (
                  wearWatches.map((watch) => (
                    <Badge key={watch.id} variant={watch.nearby ? 'success' : 'outline'}>
                      {watch.name}{watch.version ? ` · v${watch.version}` : ''}
                    </Badge>
                  ))
                ) : (
                  <Badge variant="outline">No connected watch</Badge>
                )}
              </div>
              {wearStatus?.connected && (
                <p className="text-sm text-muted-foreground">
                  {wearStatus.directTransferSupported
                    ? 'Direct phone-to-watch APK transfer is ready.'
                    : 'This watch uses the one-time legacy updater; future updates transfer directly from the phone.'}
                </p>
              )}
              {wearStatus?.connected
                && wearWatches.some((watch) => watch.version)
                && updateInfo?.latestVersion && (
                <p className="text-sm text-muted-foreground">
                  {(() => {
                    const reported = wearWatches.filter((watch) => watch.version)
                    const outdated = reported.filter((watch) => watch.version !== updateInfo.latestVersion)
                    if (outdated.length === 0) {
                      return `Watch app ${reported[0].version} is up to date.`
                    }
                    return `Watch app v${outdated[0].version} is installed; v${updateInfo.latestVersion} is available.`
                  })()}
                </p>
              )}
              <div className="flex flex-wrap items-center gap-3">
                <Button
                  size="sm"
                  onClick={() => { void handleWearUpdate() }}
                  disabled={wearUpdating || wearStatusLoading || !wearStatus?.connected || !updateInfo?.wearDownloadUrl}
                >
                  {wearUpdating ? <Loader2 className="mr-1.5 h-4 w-4 animate-spin" /> : <Download className="mr-1.5 h-4 w-4" />}
                  {wearUpdating
                    ? 'Sending update...'
                    : updateInfo?.latestVersion
                      ? `Update watch to v${updateInfo.latestVersion}`
                      : 'Update watch app'}
                </Button>
                <Button variant="outline" size="sm" onClick={() => { void refreshWearStatus() }} disabled={wearStatusLoading || wearUpdating}>
                  <RefreshCw className={`mr-1.5 h-4 w-4 ${wearStatusLoading ? 'animate-spin' : ''}`} />
                  Refresh watch
                </Button>
              </div>
              {!updateInfo?.wearDownloadUrl && (
                <p className="flex items-center gap-1.5 text-sm text-amber-600 dark:text-amber-400">
                  <AlertCircle className="h-3.5 w-3.5" />
                  The latest release has no signed Wear OS APK.
                </p>
              )}
            </Card>
          )}

          <SignInMethods token={token} />
          <AccountInvitations token={token} />
          {showAndroidPermissionsSection && (
            <Card className="space-y-3 p-5">
              <h2 className="text-base font-medium">{highlight('Android permissions')}</h2>
              <AndroidPermissionsDialog />
            </Card>
          )}

          {showThemeSection && (
            <Card className="space-y-4 p-5">
              <div>
                <h2 id="account-theme" className="text-base font-medium">{highlight('Editor theme')}</h2>
                <p className="text-sm text-muted-foreground">
                  Import a VS Code theme JSON file and apply its Monaco token colors plus a mapped shell palette.
                </p>
              </div>
              <div className="flex flex-wrap items-center gap-2">
                <input
                  ref={fileInputRef}
                  type="file"
                  accept=".json,application/json"
                  className="hidden"
                  onChange={(event) => { void handleThemeImport(event) }}
                />
                <Button variant="outline" size="sm" onClick={() => fileInputRef.current?.click()}>
                  Import theme JSON
                </Button>
                <Button variant="ghost" size="sm" disabled={!activeTheme} onClick={() => setActiveVsCodeTheme(null)}>
                  Use built-in theme
                </Button>
              </div>
              <p className="text-xs text-muted-foreground">
                Imported themes stay local to this device. The quick light/system/dark toggle falls back to the built-in theme set.
              </p>
              {importedThemes.length > 0 ? (
                <div className="space-y-2">
                  {importedThemes.map((theme) => {
                    const isActive = activeTheme?.id === theme.id
                    return (
                      <div key={theme.id} className="flex items-center justify-between gap-3 rounded-lg border px-3 py-2">
                        <div className="min-w-0">
                          <div className="flex items-center gap-2">
                            <p className="truncate text-sm font-medium">{theme.name}</p>
                            <Badge variant={isActive ? 'default' : 'outline'} className="h-5 px-1.5 text-2xs">
                              {isActive ? 'active' : theme.colorMode}
                            </Badge>
                          </div>
                          <p className="truncate text-xs text-muted-foreground">{theme.sourceLabel}</p>
                        </div>
                        <div className="flex shrink-0 items-center gap-2">
                          {!isActive && (
                            <Button variant="outline" size="sm" className="h-7 text-xs" onClick={() => setActiveVsCodeTheme(theme.id)}>
                              Apply
                            </Button>
                          )}
                          <Button variant="ghost" size="sm" className="h-7 text-xs text-destructive hover:text-destructive" onClick={() => removeVsCodeTheme(theme.id)}>
                            Remove
                          </Button>
                        </div>
                      </div>
                    )
                  })}
                </div>
              ) : (
                <p className="text-sm text-muted-foreground">No imported themes yet.</p>
              )}
            </Card>
          )}

          {showDesktopSection && (
            <Card className="space-y-4 p-5">
              <div>
                <h2 className="text-base font-medium">{highlight('Desktop')}</h2>
                <p className="text-sm text-muted-foreground">
                  Settings specific to the desktop application.
                </p>
              </div>
              <div className="flex max-w-md items-center justify-between gap-4">
                <div>
                  <Label htmlFor="close-on-window-close">Quit on window close</Label>
                  <p className="text-xs text-muted-foreground">
                    When off, closing the window minimizes Jait to the system tray.
                  </p>
                </div>
                <Switch
                  id="close-on-window-close"
                  checked={closeOnWindowClose}
                  onCheckedChange={(checked) => {
                    setCloseOnWindowClose(checked)
                    void window.jaitDesktop?.setSetting('closeOnWindowClose', checked)
                  }}
                />
              </div>
              {launchAtLoginSupported && (
                <div className="flex max-w-md items-center justify-between gap-4">
                  <div>
                    <Label htmlFor="launch-at-login">Start on PC startup</Label>
                    <p className="text-xs text-muted-foreground">
                      Automatically launch Jait when you log in to your computer.
                    </p>
                  </div>
                  <Switch
                    id="launch-at-login"
                    checked={launchAtLogin}
                    onCheckedChange={(checked) => {
                      setLaunchAtLogin(checked)
                      void window.jaitDesktop?.setLoginItem(checked)
                    }}
                  />
                </div>
              )}
            </Card>
          )}

          {showGatewaySection && (
            <Card className="space-y-4 p-5">
              <div>
                <h2 className="text-base font-medium">{highlight('Gateway connection')}</h2>
                <p className="text-sm text-muted-foreground">
                  Desktop and mobile clients can connect to a different Jait gateway.
                </p>
              </div>
              <p className="text-xs text-muted-foreground">
                Current gateway: <code className="rounded bg-muted px-1 py-0.5 text-xs">{getApiUrl()}</code>
              </p>
              {window.jaitDesktop?.configureGateway && <DesktopGatewaySetup />}
            </Card>
          )}

          {showArchiveSection && (
            <Card className="space-y-4 p-5">
              <div>
                <h2 className="text-base font-medium">{highlight('Session archive')}</h2>
                <p className="text-sm text-muted-foreground">
                  Permanently remove archived sessions and their messages from your account.
                </p>
              </div>
              <div>
                <Button variant="destructive" onClick={() => { void handleClearArchive() }} disabled={clearing}>
                  {clearing ? 'Clearing...' : 'Clear archived sessions'}
                </Button>
              </div>
            </Card>
          )}

          {showProjectArchiveSection && (
            <Card className="space-y-4 p-5">
              <div>
                <h2 className="text-base font-medium">{highlight('Project archive')}</h2>
                <p className="text-sm text-muted-foreground">
                  Restore or permanently remove archived projects and their sessions.
                </p>
              </div>
              <div className="flex flex-col gap-2 sm:flex-row sm:flex-wrap">
                <Button className="w-full sm:w-auto" variant="outline" onClick={() => { void loadArchivedProjects() }} disabled={loadingArchived}>
                  {loadingArchived ? <><LoadingIndicator /> Loading archived projects…</> : 'Show archived projects'}
                </Button>
                <Button className="w-full sm:w-auto" variant="destructive" onClick={() => { void handleClearArchivedProjects() }} disabled={clearingProjects}>
                  {clearingProjects ? 'Clearing...' : 'Clear all archived'}
                </Button>
              </div>
              {archivedProjects.length > 0 && (
                <div className="space-y-2">
                  {archivedProjects.map((project) => (
                    <div key={project.id} className="flex items-center justify-between gap-2 rounded-lg border px-3 py-2">
                      <div className="flex items-center gap-2 min-w-0">
                        <Folder className="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
                        <div className="min-w-0">
                          <p className="text-sm font-medium truncate">{project.title || project.rootPath || project.id}</p>
                          {project.rootPath && project.title && (
                            <p className="text-xs text-muted-foreground truncate">{project.rootPath}</p>
                          )}
                        </div>
                      </div>
                      <Button
                        variant="outline"
                        size="sm"
                        className="shrink-0 h-7 text-xs"
                        onClick={() => { void handleRestoreProject(project.id) }}
                        disabled={restoringId === project.id}
                      >
                        {restoringId === project.id ? (
                          <Loader2 className="mr-1.5 h-3 w-3 animate-spin" />
                        ) : (
                          <ArchiveRestore className="mr-1.5 h-3 w-3" />
                        )}
                        Restore
                      </Button>
                    </div>
                  ))}
                </div>
              )}
            </Card>
          )}




          {showChatBehaviorSection && (
            <Card className="space-y-4 p-5">
              <div>
                <h2 className="text-base font-medium">{highlight('Chat behavior')}</h2>
                <p className="text-sm text-muted-foreground">
                  What should happen when you send a message while the agent is still working?
                </p>
              </div>
              <div className="max-w-sm">
                <Label htmlFor="chat-streaming-action" className="mb-1.5 block">Default action while streaming</Label>
                <Select
                  value={chatStreamingAction}
                  onValueChange={(value) => { void onChatStreamingActionChange(value as ChatStreamingAction) }}
                >
                  <SelectTrigger id="chat-streaming-action">
                    <SelectValue placeholder="Choose a default action" />
                  </SelectTrigger>
                  <SelectContent>
                    <SelectItem value="steer">Steer — send immediately as a new user message</SelectItem>
                    <SelectItem value="queue">Queue — queue it until the current turn finishes</SelectItem>
                    <SelectItem value="thread">New thread — start a fresh side thread for it</SelectItem>
                  </SelectContent>
                </Select>
                <p className="mt-1.5 text-xs text-muted-foreground">
                  Applies to the Enter key and the send button in chat. You can still override the default per message by using the arrow/steer, queue, and new-thread actions in the composer.
                </p>
              </div>
            </Card>
          )}

          {showChatAccessSection && (
            <Card className="space-y-3 p-5">
              <div>
                <Label htmlFor="default-chat-runtime-mode" className="text-base font-medium">
                  {highlight('Default chat access mode')}
                </Label>
                <p id="default-chat-runtime-description" className="mt-1 text-sm text-muted-foreground">
                  Sets the access mode for new chats on this account. You can change it in the composer.
                </p>
              </div>
              <Select
                value={defaultChatRuntimeMode}
                onValueChange={(value) => { void saveDefaultChatRuntimeMode(value as RuntimeMode) }}
                disabled={!token || savingDefaultChatRuntimeMode}
              >
                <SelectTrigger id="default-chat-runtime-mode" aria-describedby="default-chat-runtime-description" className="w-full max-w-xs">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  <SelectItem value="supervised">Supervised</SelectItem>
                  <SelectItem value="full-access">Full access</SelectItem>
                </SelectContent>
              </Select>
            </Card>
          )}

          {showAgentSandboxSection && (
            <Card className="space-y-4 p-5">
              <div>
                <h2 className="text-base font-medium">{highlight('Agent shell sandbox')}</h2>
                <p className="text-sm text-muted-foreground">
                  Choose whether agent terminal commands default to running inside a local Docker container instead of directly on the host.
                </p>
              </div>
              <div className="flex max-w-xl items-center justify-between gap-4">
                <div>
                  <Label htmlFor="default-agent-sandbox">
                    {highlight('Run agent shell commands in Docker sandbox by default')}
                  </Label>
                  <p id="default-agent-sandbox-description" className="mt-1 text-xs text-muted-foreground">
                    Off by default. When enabled, agent commands run inside <code className="font-mono">jait/sandbox:latest</code> (auto-built if missing) with the project mounted at <code className="font-mono">/project</code>. Requires Docker or Podman on this host.
                  </p>
                </div>
                <Switch
                  id="default-agent-sandbox"
                  aria-describedby="default-agent-sandbox-description"
                  checked={defaultAgentSandbox}
                  disabled={!token || !onDefaultAgentSandboxChange || savingDefaultAgentSandbox}
                  onCheckedChange={(checked) => { void saveDefaultAgentSandbox(checked) }}
                />
              </div>
            </Card>
          )}

          {!showThemeSection && !showUpdateSection && !showAndroidDownloadSection && !showDesktopSection && !showGatewaySection && !showArchiveSection && !showProjectArchiveSection && !showChatAccessSection && !showAgentSandboxSection && !showChatBehaviorSection && emptyState}
        </TabsContent>

        <TabsContent value="voice" className="space-y-5">
          {showVoiceSection && (
            <VoiceSettings
              apiKeys={apiKeys}
              envSet={envSet}
              onSaveApiKeys={onSaveApiKeys}
              sttProvider={sttProvider}
              onSttProviderChange={onSttProviderChange}
              onOpenApiSettings={() => { setSearch(''); setActiveTab('api') }}
              wakeWordEnabled={wakeWordEnabled}
              wakeWordPreset={wakeWordPreset}
              onWakeWordPresetChange={onWakeWordPresetChange}
              wakeWordSupported={wakeWordSupported}
              wakeWordError={wakeWordError}
              onToggleWakeWord={onToggleWakeWord}
              signedIn={!!token}
            />
          )}
          {showMeetingSection && <MeetingRecordingSettings />}
          {!showVoiceSection && !showMeetingSection && emptyState}
        </TabsContent>

        <TabsContent value="api" className="space-y-6">
          {(showJaitBackendSection || filteredApiFields.some((field) => field.startsWith('SYSTEM_ONE_') || field.startsWith('JEV_'))) && (
            <Card className="space-y-3 p-5">
              <div>
                <h2 className="text-base font-medium">{highlight('Jait provider models')}</h2>
                <p className="text-sm text-muted-foreground">
                  The Jait provider needs two models, and you choose both: a <strong>System Two Model</strong> for
                  reasoning and a <strong>System One Model</strong> for bounded decisions. Neither is restricted to a
                  specific vendor.
                </p>
              </div>
              <ul className="space-y-2">
                {jaitModelRequirements.map((requirement) => (
                  <li key={requirement.key} className="flex items-start gap-3">
                    {requirement.configured
                      ? <CheckCircle2 className="mt-0.5 h-4 w-4 shrink-0 text-emerald-600 dark:text-emerald-500" />
                      : <AlertCircle className="mt-0.5 h-4 w-4 shrink-0 text-destructive" />}
                    <div className="space-y-0.5">
                      <div className="flex flex-wrap items-center gap-2">
                        <span className="text-sm font-medium">{highlight(requirement.label)}</span>
                        <Badge variant={requirement.configured ? 'secondary' : 'destructive'} className="text-2xs">
                          {requirement.configured ? 'Configured' : 'Required'}
                        </Badge>
                      </div>
                      <p className="text-xs text-muted-foreground">
                        {requirement.description} — {requirement.detail}
                      </p>
                    </div>
                  </li>
                ))}
              </ul>
            </Card>
          )}
          {showJaitBackendSection && (
            <Card className="space-y-4 p-5">
              <div>
                <h2 className="text-base font-medium">{highlight('System Two Model')}</h2>
                <p className="text-sm text-muted-foreground">
                  The Jait provider's own reasoning model (System Two). Configure named inference backends; the model picker combines their catalogues and routes each request to the instance that supplied the model. Bounded decisions are delegated to the separately configured System One Model below under API keys.
                </p>
              </div>
              <div className="max-w-sm">
                <Label htmlFor="jait-backend" className="mb-1.5 block">Fallback backend type</Label>
                <Select
                  value={jaitBackend}
                  onValueChange={(value) => { void onJaitBackendChange(value as JaitBackend) }}
                >
                  <SelectTrigger id="jait-backend">
                    <SelectValue placeholder="Select backend" />
                  </SelectTrigger>
                  <SelectContent>
                    {BACKEND_OPTIONS.map((option) => (
                      <SelectItem key={option.type} value={option.type}>
                        <span className="flex items-center gap-2">
                          <option.icon size={16} className="shrink-0" />
                          <span>{option.label}</span>
                        </span>
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
                <p className="mt-1.5 text-xs text-muted-foreground">
                  Used for legacy or manually entered model IDs. Models picked from a named instance always route to that exact instance.
                </p>
              </div>
              <div>
                <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
                  <div>
                    <Label>Backend instances</Label>
                    <p className="mt-1 text-xs text-muted-foreground">
                      Add any backend type more than once. Each instance contributes its models and keeps its own URL, key, and defaults. New rows are revealed and focused so you can choose a type and enter its path.
                    </p>
                  </div>
                  <Button variant="outline" size="sm" onClick={handleAddBackendInstance}>
                    <Plus className="mr-1.5 h-3.5 w-3.5" />
                    Add backend
                  </Button>
                </div>
                <div className="space-y-3">
                  {backendInstancesDraft.map((instance) => (
                    <div
                      key={instance.id}
                      ref={(element) => {
                        if (element) backendInstanceRefs.current.set(instance.id, element)
                        else backendInstanceRefs.current.delete(instance.id)
                      }}
                      data-backend-instance-id={instance.id}
                      tabIndex={-1}
                      className="space-y-3 rounded-md border p-3 focus-visible:ring-2 focus-visible:ring-ring"
                    >
                      <div className="flex items-start gap-2">
                        <div className="grid min-w-0 flex-1 gap-2 sm:grid-cols-2">
                          <Select
                            value={instance.type}
                            onValueChange={(value) => updateBackendInstance(instance.id, { type: value as JaitBackend })}
                          >
                            <SelectTrigger aria-label="Backend type" data-backend-instance-type>
                              <SelectValue placeholder="Select backend type" />
                            </SelectTrigger>
                            <SelectContent>
                              {BACKEND_OPTIONS.map((option) => (
                                <SelectItem key={option.type} value={option.type}>
                                  <span className="flex items-center gap-2">
                                    <option.icon size={16} className="shrink-0" />
                                    <span>{option.label}</span>
                                  </span>
                                </SelectItem>
                              ))}
                            </SelectContent>
                          </Select>
                          <Input
                            ignorePasswordManagers
                            aria-label="Backend instance name"
                            placeholder="Instance name"
                            value={instance.name}
                            onChange={(event) => updateBackendInstance(instance.id, { name: event.target.value })}
                          />
                        </div>
                        <Button
                          variant="ghost"
                          size="icon"
                          aria-label={`Remove ${instance.name}`}
                          disabled={backendInstancesDraft.length === 1}
                          onClick={() => setBackendInstancesDraft((instances) => instances.filter((item) => item.id !== instance.id))}
                        >
                          <Trash2 className="h-4 w-4" />
                        </Button>
                      </div>
                      <div className="grid gap-2 lg:grid-cols-2">
                        <Input
                          ignorePasswordManagers
                          aria-label="Backend base URL"
                          placeholder={instance.type ? JAIT_BACKEND_DEFAULT_URLS[instance.type] : 'https://your-backend.example.com/v1'}
                          value={instance.baseUrl}
                          onChange={(event) => updateBackendInstance(instance.id, { baseUrl: event.target.value })}
                        />
                        <Input
                          ignorePasswordManagers
                          aria-label="Backend API key"
                          type="password"
                          placeholder={instance.type === 'ollama' ? 'API key (optional)' : 'API key'}
                          value={instance.apiKey}
                          onChange={(event) => updateBackendInstance(instance.id, { apiKey: event.target.value })}
                        />
                        <Input
                          ignorePasswordManagers
                          aria-label="Default model"
                          placeholder="Default model (optional)"
                          value={instance.model}
                          onChange={(event) => updateBackendInstance(instance.id, { model: event.target.value })}
                        />
                        {instance.type === 'ollama' && (
                          <Input
                            ignorePasswordManagers
                            aria-label="Ollama context window"
                            type="number"
                            min={2048}
                            step={1024}
                            inputMode="numeric"
                            placeholder="num_ctx (default 32768)"
                            value={instance.numCtx}
                            onChange={(event) => updateBackendInstance(instance.id, { numCtx: event.target.value })}
                          />
                        )}
                      </div>
                      <div className="flex flex-wrap items-center gap-2 border-t pt-2">
                        <Button
                          variant="outline"
                          size="sm"
                          onClick={() => { void handleTestBackendInstance(instance) }}
                          disabled={backendTestingId === instance.id || !instance.type || !instance.baseUrl.trim()}
                        >
                          {backendTestingId === instance.id
                            ? <Loader2 className="mr-1.5 h-3.5 w-3.5 animate-spin" />
                            : <Network className="mr-1.5 h-3.5 w-3.5" />}
                          Test connection
                        </Button>
                        {backendTestResults[instance.id] && (
                          <span className={cn('text-sm', backendTestResults[instance.id].ok ? 'text-emerald-600 dark:text-emerald-500' : 'text-destructive')}>
                            {backendTestResults[instance.id].message}
                          </span>
                        )}
                      </div>
                    </div>
                  ))}
                </div>
                {backendInstancesDraft.some((instance) => instance.type === 'omniroute') && (
                  <p className="mt-3 text-xs text-amber-600 dark:text-amber-500">
                    OmniRoute can forward repository content to third-party providers. Review the providers enabled in each router.
                  </p>
                )}
                <p className="mt-3 text-xs text-muted-foreground">
                  Backend instances are saved together with the other API settings using the page Save button below.
                </p>
              </div>
              <div className="max-w-sm">
                <Label htmlFor="jait-max-rounds" className="mb-1.5 block">Agent checkpoint interval</Label>
                <div className="flex items-center gap-2">
                  <Input
                    ignorePasswordManagers
                    id="jait-max-rounds"
                    type="number"
                    min={1}
                    max={200}
                    inputMode="numeric"
                    placeholder="64"
                    value={maxRoundsDraft}
                    onChange={(event) => setMaxRoundsDraft(event.target.value)}
                    className="w-28"
                  />
                  <Button
                    variant="outline"
                    size="sm"
                    onClick={() => { void handleSaveMaxRounds() }}
                    disabled={savingMaxRounds || !maxRoundsDirty}
                  >
                    {savingMaxRounds ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : 'Save'}
                  </Button>
                </div>
                <p className="mt-1.5 text-xs text-muted-foreground">
                  How often a long-running agent compacts context and reassesses its remaining work. It continues automatically after each checkpoint (default 64). Leave blank to use the gateway default. Max 200.
                </p>
              </div>
            </Card>
          )}
      {filteredApiFields.length > 0 ? (<>
        <p className="text-sm text-muted-foreground">
          Values stored here are user-specific and override environment defaults for your account.
        </p>
        {API_FIELD_GROUPS.map((group) => {
          const groupFields = group.fields.filter((f) => filteredApiFields.includes(f))
          if (groupFields.length === 0) return null
          const GroupIcon = getFieldIcon(groupFields[0] as FieldName)
          return (
            <Collapsible key={group.label} defaultOpen={group.label === 'System One Model'}>
              <Card className="p-0 overflow-hidden">
                <CollapsibleTrigger className="flex w-full items-center gap-2 px-5 py-3.5 text-left hover:bg-muted/50 transition-colors group">
                  <ChevronRight className="h-4 w-4 text-muted-foreground transition-transform group-data-[state=open]:rotate-90" />
                  {GroupIcon ? <GroupIcon size={16} className="text-muted-foreground" /> : <Key className="h-4 w-4 text-muted-foreground" />}
                  <span className="text-sm font-semibold">{highlight(group.label)}</span>
                </CollapsibleTrigger>
                <CollapsibleContent>
                  {group.label === 'Auto model selection' && <p className="px-5 pb-4 text-sm text-muted-foreground">Auto uses System One to choose models for chat and subagents. Add an optional <a className="underline" href="https://artificialanalysis.ai/data-api/docs" target="_blank" rel="noreferrer">Artificial Analysis</a> key for daily Intelligence Index scores and benchmark costs per task. Only the catalog is requested. Your prompts stay out of these requests.</p>}
                  {group.label === 'System One Model'  && <p className="px-5 pb-4 text-sm text-muted-foreground">System One handles bounded decisions for the Jait provider: tool selection, prompt context and memory ranking, recovery advice, and decision.evaluate. It can be <strong>any</strong> model — point it at any OpenAI-compatible endpoint with <code className="rounded bg-muted px-1 py-0.5 text-2xs">SYSTEM_ONE_BASE_URL</code> (e.g. <code className="rounded bg-muted px-1 py-0.5 text-2xs">https://api.openai.com/v1</code>), <code className="rounded bg-muted px-1 py-0.5 text-2xs">SYSTEM_ONE_API_KEY</code>, and <code className="rounded bg-muted px-1 py-0.5 text-2xs">SYSTEM_ONE_MODEL</code>. The base URL may be keyless for local servers (e.g. Ollama). Leave the base URL empty to use TypeSafe Jev via <code className="rounded bg-muted px-1 py-0.5 text-2xs">JEV_API_KEY</code> (model defaults to jev-latest). Relevant request context is sent to the configured endpoint. Leave everything empty to keep existing behavior.</p>}
                  <div className="grid gap-4 px-5 pb-5 md:grid-cols-2">
                    {groupFields.map((field) => {
                      const secret = isSecretField(field)
                      const shown = !!visible[field]
                      return (
                        <div key={field} className="space-y-1.5">
                          <div className="flex items-center gap-1.5">
                            <Label htmlFor={`api-${field}`} className="font-mono text-xs">{highlight(field)}</Label>
                            {renderSourceBadge(field as FieldName)}
                          </div>
                          <div className="relative">
                            <Input
                              ignorePasswordManagers
                              id={`api-${field}`}
                              type={secret && !shown ? 'password' : 'text'}
                              value={draft[field] ?? ''}
                              onChange={(event) => {
                                setDraft((prev) => ({ ...prev, [field]: event.target.value }))
                              }}
                              placeholder={envSet[field] ? '(set via .env)' : '(empty)'}
                              className={secret ? 'pr-9' : ''}
                            />
                            {secret && (
                              <button
                                type="button"
                                className="absolute right-2.5 top-1/2 -translate-y-1/2 text-muted-foreground hover:text-foreground transition-colors"
                                onClick={() => toggleVisibility(field)}
                                tabIndex={-1}
                                aria-label={shown ? 'Hide value' : 'Show value'}
                              >
                                {shown ? <EyeOff className="h-4 w-4" /> : <Eye className="h-4 w-4" />}
                              </button>
                            )}
                          </div>
                        </div>
                      )
                    })}
                  </div>
                  <div className="border-t px-5 py-4">
                    <div className="flex flex-wrap items-center gap-3">
                      {group.label === 'OmniRoute' && (
                        <>
                          <Button
                            variant="outline"
                            size="sm"
                            onClick={() => { void handleTestOmniRoute() }}
                            disabled={omniRouteTesting}
                          >
                            {omniRouteTesting
                              ? <Loader2 className="mr-1.5 h-3.5 w-3.5 animate-spin" />
                              : <Network className="mr-1.5 h-3.5 w-3.5" />}
                            Test connection
                          </Button>
                          {omniRouteResult && (
                            <span className={cn('text-sm', omniRouteResult.ok ? 'text-emerald-600 dark:text-emerald-500' : 'text-destructive')}>
                              {omniRouteResult.message}
                            </span>
                          )}
                        </>
                      )}
                      <Button
                        variant="outline"
                        size="sm"
                        onClick={() => { void handleResetProviderModels() }}
                        disabled={resettingModels}
                      >
                        {resettingModels
                          ? <Loader2 className="mr-1.5 h-3.5 w-3.5 animate-spin" />
                          : <RefreshCw className="mr-1.5 h-3.5 w-3.5" />}
                        Reset models
                      </Button>
                      {resetMsg && (
                        <span className={cn('text-sm', resetMsg.startsWith('Failed') ? 'text-destructive' : 'text-emerald-600 dark:text-emerald-500')}>
                          {resetMsg}
                        </span>
                      )}
                    </div>
                    {group.label === 'OmniRoute' && (
                      <p className="mt-2 text-xs text-muted-foreground">
                        Probed from the gateway, not your browser — that is the connection that
                        actually has to work. Tests the values shown above, saved or not.
                      </p>
                    )}
                  </div>
                </CollapsibleContent>
              </Card>
            </Collapsible>
          )
        })}
      </>) : null}
      {showProviderAccountsSection && providerAccountsCard}
      {filteredApiFields.length === 0 && !showJaitBackendSection && !showProviderAccountsSection && emptyState}
        </TabsContent>

        <TabsContent value="tools" className="space-y-6">
      {showToolApprovalsSection && <ToolApprovalsSettings token={token} />}
      {showToolsSection && <ToolSettings token={token} />}
      {!showToolApprovalsSection && !showToolsSection && emptyState}
        </TabsContent>

        <TabsContent value="extensions" className="space-y-6">
          {showExtensionsSection ? <ExtensionSettings token={token} /> : emptyState}
        </TabsContent>

        <TabsContent value="skills" className="space-y-6">
          {showSkillsSection ? <SkillSettings token={token} /> : emptyState}
        </TabsContent>

        <TabsContent value="email" className="space-y-8">
          <EmailSettings token={token} />
          <CalendarSettings token={token} />
        </TabsContent>

        <TabsContent value="channels" className="space-y-6">
          {showChannelsSection ? <ChannelSettings token={token} /> : emptyState}
        </TabsContent>

        <TabsContent value="shortcuts" className="space-y-6">
          <KeyboardShortcutSettings search={search} />
        </TabsContent>

        <TabsContent value="usage" className="space-y-6">
          <UsageSettings token={token} />
        </TabsContent>

        <TabsContent value="nodes" className="space-y-6">
          <NodesPermissionsTab token={token} focusNodeId={focusNodeId} />
        </TabsContent>

        <TabsContent value="activity" className="space-y-6">
      {showActivitySection && activityEvents && activityEvents.length > 0 && (
        <Card className="p-5 space-y-4">
          <div>
            <h2 className="text-base font-medium">{highlight('Recent activity')}</h2>
            <p className="text-sm text-muted-foreground">
              Recent chat messages and terminal sessions.
            </p>
          </div>
          <ActivityFeed events={activityEvents} />
        </Card>
      )}
      {showActivitySection && (!activityEvents || activityEvents.length === 0) && (
        <Card className="p-5">
          <p className="text-sm text-muted-foreground">No recent activity yet.</p>
        </Card>
      )}
      {!showActivitySection && emptyState}
        </TabsContent>

        <TabsContent value="changelog" className="space-y-6">
          <div className="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
            <div>
              <h2 className="flex items-center gap-2 text-base font-medium">
                <ArrowUpCircle className="h-4 w-4" />
                What&apos;s new
              </h2>
              <p className="text-sm text-muted-foreground">
                Release notes and changes for recent versions.
              </p>
            </div>
            <Button variant="outline" size="sm" onClick={onCheckChangelog} disabled={releasesLoading} className="w-fit">
              {releasesLoading ? <Loader2 className="mr-1.5 h-3.5 w-3.5 animate-spin" /> : <RefreshCw className="mr-1.5 h-3.5 w-3.5" />}
              Refresh
            </Button>
          </div>

          {releasesLoading && !releases ? (
            <Card>
              <LoadingState label="Loading release notes…" />
            </Card>
          ) : releases && releases.length > 0 ? (
            <div className="space-y-4">
              {releases.map((release) => (
                <Card key={release.version} className="space-y-3 p-5">
                  <div className="flex flex-wrap items-center gap-2">
                    <h3 className="text-base font-semibold">v{release.version}</h3>
                    {release.version === updateInfo?.latestVersion && (
                      <Badge variant="default" className="text-2xs">latest</Badge>
                    )}
                    {release.version !== updateInfo?.latestVersion && release.version === updateInfo?.currentVersion && (
                      <Badge variant="outline" className="text-2xs">current</Badge>
                    )}
                    {release.url && (
                      <a
                        href={release.url}
                        target="_blank"
                        rel="noreferrer"
                        className="ml-auto inline-flex items-center gap-1 text-xs text-muted-foreground hover:text-foreground"
                      >
                        <ExternalLink className="h-3 w-3" />
                        GitHub release
                      </a>
                    )}
                  </div>
                  {release.publishedAt && (
                    <p className="text-xs text-muted-foreground">
                      Released {new Date(release.publishedAt).toLocaleDateString()}
                    </p>
                  )}
                  {release.commits.length > 0 ? (
                    <ul className="space-y-1.5">
                      {release.commits.map((commit) => (
                        <li key={commit.sha || commit.message} className="flex items-start gap-2 text-sm">
                          <span className="mt-1.5 h-1.5 w-1.5 shrink-0 rounded-full bg-muted-foreground/50" />
                          <span className="[overflow-wrap:anywhere]">{commit.message}</span>
                        </li>
                      ))}
                    </ul>
                  ) : (
                    <p className="text-sm text-muted-foreground">No change details available for this release.</p>
                  )}
                </Card>
              ))}
            </div>
          ) : (
            <Card className="p-5">
              <p className="text-sm text-muted-foreground">
                No release notes available{updateInfo ? ` for v${updateInfo.currentVersion}` : ''}. Check for updates or refresh to try again.
              </p>
            </Card>
          )}
        </TabsContent>
        </div>
        {showApiFooter && (
          <div
            data-settings-api-footer
            className="sticky bottom-0 z-30 border-t bg-background/95 backdrop-blur supports-[backdrop-filter]:bg-background/80"
          >
            <div className="mx-auto flex max-w-5xl flex-wrap items-center gap-x-3 gap-y-2 px-4 py-2 sm:px-6">
              <Button onClick={() => { void handleSave() }} disabled={saving || !isDirty || saveBlockedByJaitModels}>
                {saving ? 'Saving...' : 'Save API settings'}
              </Button>
              <Button variant="ghost" onClick={handleDiscard} disabled={!isDirty}>
                Discard
              </Button>
              {saveBlockedByJaitModels && (
                <span className="text-sm text-amber-600 dark:text-amber-500">
                  {systemOneInvalid
                    ? 'Finish System One: add a base URL or API key.'
                    : 'Finish each backend: choose a type and enter a name and base URL.'}
                </span>
              )}
              {status && <span role="status" className="text-sm text-muted-foreground [overflow-wrap:anywhere]">{status}</span>}
              {error && <span role="alert" className="text-sm text-destructive [overflow-wrap:anywhere]">{error}</span>}
            </div>
          </div>
        )}
      </Tabs>
      <ProviderLoginDialog
        login={terminalLogin}
        onClose={() => setTerminalLogin(null)}
        onComplete={() => { void loadProviderAccounts() }}
      />
    </div>
  )
}
