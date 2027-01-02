import { subscribeGatewayEvents } from '@/lib/gateway-events'
/**
 * Live provider subscription usage, grouped by configured provider profile.
 */
import { isCodexUsageConnectionError, type OllamaUsageSetup } from '@jait/shared'
import { OllamaUsageSetupPanel } from './ollama-usage-setup'
import { ChatUsagePanel } from './chat-usage-panel'
import { useCallback, useEffect, useState, useSyncExternalStore } from 'react'
import { CircleAlert, Loader2, RefreshCw } from 'lucide-react'
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from '@/components/ui/dialog'
import { getAuthToken } from '@/lib/auth-token'
import { getApiUrl } from '@/lib/gateway-url'
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs'
import { Button } from '@/components/ui/button'
import { resolveProviderIcon } from '@/components/icons/provider-icons'
import { RemoteProviderLogo } from '@/components/chat/provider-model-selector'
import { describeResetCredits, describeUsageReset, quotaLabel, type UsageResetCredits } from '@/lib/usage-resets'

import { getRefreshingUsageProfiles, getUsageSummary, subscribeUsageSummary, refreshUsageSummary } from '@/lib/usage-summary-store'
import { TooltipHint } from '@/components/ui/tooltip'

interface UsageQuotaSnapshot {
  accountId: string
  rateLimitType: string
  providerType: string
  status: string | null
  utilization: number | null
  resetsAt: string | null
  /** How the gateway obtained `resetsAt`; Ollama reconstructs, other providers report. */
  resetSource?: string | null
  isUsingOverage: boolean
  updatedAt: string
  planType: string | null
  windowDurationMins: number | null
  credits: {
    hasCredits?: boolean
    unlimited?: boolean
    balance?: string | null
  } | null
  /** Unused "reset buttons" the provider granted (Codex's rate limit reset credits). */
  resetCredits?: UsageResetCredits | null
  models: Array<{ name: string; requestCount: number }>
  activityCost: string | null
  requestCount?: number | null
  quotaRefreshMissing?: boolean
  usagePeriod?: { from: string; until: string; range: string } | null
  label?: string | null
  groupName?: string | null
  groupDescription?: string | null
}

interface UsageProfile {
  id: string
  providerType: string
  providerLabel: string
  profileLabel: string
  locationLabel: string
  nodeId?: string
  nodeName?: string
  /** Signed-in account behind the profile (e.g. the Ollama Cloud email). */
  accountLabel?: string | null
  /** Subscription plan reported by the provider (e.g. Codex "plus"). */
  planType?: string | null
  /** Registry-advertised logo for this provider type, when known. */
  iconUrl?: string | null
  /**
   * Whether the gateway can read subscription quota for this provider type.
   * False means the provider exposes no quota to Jait, so empty quotas are
   * final — not a missing or failed refresh.
   */
  usageSupported?: boolean
  ollamaSetup?: OllamaUsageSetup
  openRouterKeyUsage?: { usage: number; limitRemaining: number | null }
  quotas: UsageQuotaSnapshot[]
  error: string | null
}

const usd = new Intl.NumberFormat(undefined, {
  style: 'currency', currency: 'USD', maximumFractionDigits: 4,
})

export interface UsageSummary {
  generatedAt: string
  profiles: UsageProfile[]
}

function formatDateTime(iso: string | null): string {
  if (!iso) return '—'
  const date = new Date(iso)
  if (Number.isNaN(date.getTime())) return '—'
  return date.toLocaleString(undefined, {
    month: 'short',
    day: 'numeric',
    hour: 'numeric',
    minute: '2-digit',
  })
}

function UsageBar({ quota }: { quota: UsageQuotaSnapshot }) {
  const percent = quota.utilization == null
    ? null
    : Math.round(Math.min(1, Math.max(0, quota.utilization)) * 100)
  const reset = quota.quotaRefreshMissing ? null : describeUsageReset(quota.resetsAt, quota.resetSource ?? null)

  return (
    <div className="space-y-1.5">
      <div className="flex items-center justify-between gap-3 text-sm">
        <span>
          {quota.label ?? (quota.providerType === 'ollama' && quota.rateLimitType === 'five_hour' ? 'Session usage (5-hour limit)' : quotaLabel(quota.rateLimitType))}
        </span>
        <span className="shrink-0 tabular-nums font-medium">
          {quota.requestCount != null ? `${quota.requestCount.toLocaleString()} requests` : percent == null ? (quota.status ?? 'Unavailable') : `${percent}% used${quota.status === 'rejected' && percent < 100 ? ' · limit reached' : ''}${quota.quotaRefreshMissing ? ' (last reported)' : ''}`}
        </span>
      </div>
      {percent != null && (
        <div className="h-2 overflow-hidden rounded-full bg-muted">
          <div
            className={`h-full rounded-full transition-[width,background-color] ${
              quota.status === 'rejected' || percent >= 90 ? 'bg-red-500' : percent >= 75 ? 'bg-amber-500' : 'bg-emerald-500'
            }`}
            style={{ width: `${percent}%` }}
          />
        </div>
      )}
      <div className="flex flex-wrap gap-x-3 gap-y-1 text-xs text-muted-foreground">
        {quota.usagePeriod && <span>{formatDateTime(quota.usagePeriod.from)} – {formatDateTime(quota.usagePeriod.until)}</span>}
        {reset && (
          <TooltipHint content={reset.title}>
            <span>
              {reset.text}
              {reset.estimated ? ' · est.' : ''}
            </span>
          </TooltipHint>
        )}
        <span>Updated {formatDateTime(quota.updatedAt)}</span>
        {quota.activityCost && <span>{quota.providerType === 'ollama' && quota.rateLimitType === 'monthly' ? quota.activityCost : `Cost ${quota.activityCost}`}</span>}
        {quota.providerType === 'ollama' && quota.rateLimitType === 'monthly' && quota.credits?.balance != null && <span>Purchased credits ${quota.credits.balance}</span>}
      </div>
      {quota.quotaRefreshMissing && <p className="text-xs text-muted-foreground">Last reported quota. The latest Ollama response did not refresh session or weekly usage.</p>}
      {quota.requestCount != null && <p className="text-xs text-muted-foreground">This response contains request activity only; it does not refresh subscription quota.</p>}
      {quota.models.length > 0 && (
        <div className="flex flex-wrap gap-1.5 pt-0.5">
          {quota.models.map((model) => (
            <span key={model.name} className="rounded-full bg-muted px-2 py-0.5 text-xs text-muted-foreground">
              {model.name}: {model.requestCount}
            </span>
          ))}
        </div>
      )}
    </div>
  )
}

function groupQuotas(quotas: UsageQuotaSnapshot[]): Array<{
  name: string | null
  description: string | null
  items: UsageQuotaSnapshot[]
}> {
  const groups: Array<{ name: string | null; description: string | null; items: UsageQuotaSnapshot[] }> = []
  const byName = new Map<string | null, { name: string | null; description: string | null; items: UsageQuotaSnapshot[] }>()
  for (const quota of quotas) {
    const key = quota.groupName ?? null
    let group = byName.get(key)
    if (!group) {
      group = { name: key, description: quota.groupDescription ?? null, items: [] }
      byName.set(key, group)
      groups.push(group)
    } else if (!group.description && quota.groupDescription) {
      group.description = quota.groupDescription
    }
    group.items.push(quota)
  }
  return groups
}

const RESET_MESSAGES: Record<string, string> = {
  reset: 'Reset spent. Your limits were cleared.',
  nothingToReset: 'Nothing to reset right now: no limit window is eligible.',
  noCredit: 'No reset credits are available.',
  alreadyRedeemed: 'This reset was already spent.',
}

function SpendResetButton({ profile, retry, disabled, onMessage }: { profile: UsageProfile; retry: () => Promise<void>; disabled: boolean; onMessage: (message: string | null) => void }) {
  const [confirming, setConfirming] = useState(false)
  const [spending, setSpending] = useState(false)
  const setMessage = onMessage

  async function spend() {
    setSpending(true)
    setMessage(null)
    try {
      const token = getAuthToken()
      if (!token) throw new Error('Sign in to Jait again to spend a reset.')
      const response = await fetch(`${getApiUrl()}/api/provider-usage/codex/${encodeURIComponent(profile.id)}/reset-credit`, {
        method: 'POST',
        headers: { Authorization: `Bearer ${token}`, 'Content-Type': 'application/json' },
        body: JSON.stringify({ idempotencyKey: crypto.randomUUID() }),
      })
      const body = await response.json().catch(() => null) as { outcome?: string; error?: string } | null
      if (!response.ok) throw new Error(body?.error ?? 'Could not spend the reset.')
      setMessage(RESET_MESSAGES[body?.outcome ?? ''] ?? 'Reset request finished.')
      setConfirming(false)
      await retry()
    } catch (error) {
      setMessage(error instanceof Error ? error.message : 'Could not spend the reset.')
    } finally {
      setSpending(false)
    }
  }

  return (
    <div className="mt-1 space-y-1">
      {confirming ? (
        <div className="flex items-center gap-2">
          <span className="text-xs text-muted-foreground">Spend one reset and clear your limits now?</span>
          <Button size="sm" onClick={spend} disabled={spending || disabled}>{spending ? 'Spending…' : 'Confirm'}</Button>
          <Button size="sm" variant="outline" onClick={() => setConfirming(false)} disabled={spending}>Cancel</Button>
        </div>
      ) : (
        <Button size="sm" variant="outline" onClick={() => { setMessage(null); setConfirming(true) }} disabled={disabled}>Use reset</Button>
      )}
    </div>
  )
}

function isCodexUnavailable(profile: UsageProfile) {
  return profile.providerType === 'codex' &&
    (isCodexUsageConnectionError(profile.error) || profile.error === 'Codex usage request timed out')
}

function ProfileUsage({ profile, retry, busy, refreshing }: {
  profile: UsageProfile
  retry: () => Promise<void>
  busy: boolean
  refreshing: boolean
}) {
  const [resetMessage, setResetMessage] = useState<string | null>(null)
  const plan = profile.planType ?? profile.quotas.find((quota) => quota.planType)?.planType
  const credits = profile.quotas.find((quota) => quota.credits)?.credits
  const resetCredits = describeResetCredits(profile.quotas.find((quota) => quota.resetCredits)?.resetCredits)
  const hasGroups = profile.quotas.some((quota) => Boolean(quota.groupName))
  const groupedQuotas = hasGroups ? groupQuotas(profile.quotas) : null
  const codexUnavailable = isCodexUnavailable(profile)

  return (
    <div className="space-y-4" aria-busy={refreshing || undefined}>
      <div className="flex flex-wrap items-start justify-between gap-2">
        <div>
          <h3 className="flex items-center gap-2 font-medium">
            {profile.profileLabel}
            {refreshing && <Loader2 aria-hidden="true" className="h-3.5 w-3.5 shrink-0 animate-spin text-muted-foreground" />}
          </h3>
          <p className="text-sm text-muted-foreground">
            {profile.providerLabel} · {profile.locationLabel === 'Remote profile' ? (profile.nodeName ?? profile.locationLabel) : profile.locationLabel}
          </p>
          {profile.accountLabel && (
            <p className="truncate text-xs text-muted-foreground">{profile.accountLabel}</p>
          )}
          {profile.providerType === 'claude-code' && !resetCredits && (
            <p className="text-xs text-muted-foreground">
              Free reset availability: <a className="text-primary underline" href="https://claude.ai/settings/usage" target="_blank" rel="noopener noreferrer">Check in Claude</a>
            </p>
          )}
          {profile.providerType === 'codex' && (
            <p className="text-xs text-muted-foreground">
              Reset availability: <a className="text-primary underline" href="https://chatgpt.com/codex/settings/usage" target="_blank" rel="noopener noreferrer">Check in Codex</a>
            </p>
          )}
          {resetCredits && (
            <TooltipHint content={`${resetCredits.title}\nSpend a reset to clear your limits immediately.`}>
              <p
                className="text-xs text-emerald-600 dark:text-emerald-400"
              >
                ↺ {resetCredits.text}
              </p>
            </TooltipHint>
          )}
          {resetCredits && profile.providerType === 'codex' && profile.locationLabel === 'Gateway profile' && (
            <SpendResetButton profile={profile} retry={retry} disabled={busy} onMessage={setResetMessage} />
          )}
          {resetMessage && (
            <p role="status" className="mt-1 text-xs text-muted-foreground">{resetMessage}</p>
          )}
        </div>
        {plan && (
          <span className="rounded-full bg-muted px-2.5 py-1 text-xs capitalize text-muted-foreground">
            {plan === 'prolite' && profile.providerType === 'codex' ? 'Pro Lite' : plan}
          </span>
        )}
      </div>

      {!refreshing && profile.error && profile.quotas.length > 0 && (
        <p role="status" className="text-sm text-muted-foreground">
          {codexUnavailable
            ? 'Couldn’t reach Codex. Showing the last reported usage.'
            : `Refresh issue: ${profile.error}`}
        </p>
      )}

      {profile.openRouterKeyUsage ? (
        <div className="space-y-2 rounded-lg border p-4 text-sm">
          <dl className="space-y-1">
            <div className="flex justify-between gap-3">
              <dt>API key spend</dt>
              <dd className="tabular-nums">{usd.format(profile.openRouterKeyUsage.usage)}</dd>
            </div>
            <div className="flex justify-between gap-3">
              <dt>Remaining key limit</dt>
              <dd className="tabular-nums">{profile.openRouterKeyUsage.limitRemaining === null
                ? 'No key limit set' : usd.format(profile.openRouterKeyUsage.limitRemaining)}</dd>
            </div>
          </dl>
          <p className="text-muted-foreground">Account balance unavailable. Auto skips paid OpenRouter models.</p>
        </div>
      ) : profile.quotas.length > 0 ? (
        <div className="space-y-4 rounded-lg border p-4">
          {groupedQuotas ? (
            groupedQuotas.map((group, index) => (
              <div key={group.name ?? `group-${index}`} className={index > 0 ? 'space-y-3 border-t pt-4' : 'space-y-3'}>
                {group.name && (
                  <div className="space-y-0.5">
                    <h4 className="text-xs font-semibold uppercase tracking-wide text-muted-foreground">{group.name}</h4>
                    {group.description && (
                      <p className="text-xs text-muted-foreground">{group.description}</p>
                    )}
                  </div>
                )}
                {group.items.map((quota) => (
                  <UsageBar key={quota.rateLimitType} quota={quota} />
                ))}
              </div>
            ))
          ) : (
            profile.quotas.map((quota) => (
              <UsageBar key={quota.rateLimitType} quota={quota} />
            ))
          )}
          {credits && (
            <p className="border-t pt-3 text-xs text-muted-foreground">
              Credits: {credits.unlimited ? 'Unlimited' : (credits.balance ?? (credits.hasCredits ? 'Available' : 'None'))}
            </p>
          )}
        </div>
      ) : (
        <div className="rounded-lg border bg-muted/30 px-4 py-3 text-sm text-muted-foreground">
          {refreshing ? 'Checking usage…' : codexUnavailable ? 'Couldn’t reach Codex. Try refreshing in a moment.' : profile.error ?? (
            profile.usageSupported === false
              ? `${profile.providerLabel} does not report subscription usage to Jait, so there are no limits to show for this profile.`
              : profile.providerType === 'openrouter'
                ? 'Refresh to check OpenRouter API key usage.'
                : profile.providerType === 'claude-code'
                ? 'Claude has not reported subscription limits for this profile yet. Start a Claude chat once, then refresh.'
                : 'This provider has not reported subscription usage for this profile yet. Start a chat with it once, then refresh.'
          )}
        </div>
      )}

      {profile.providerType === 'ollama' && (profile.error || profile.quotas.length === 0 || profile.quotas.every(quota => quota.rateLimitType === 'request_activity')) && (
        <OllamaUsageSetupPanel setup={profile.ollamaSetup} connected={Boolean(profile.accountLabel)} retry={retry} loading={busy} />
      )}
      {profile.providerType === 'ollama' && !profile.error && profile.quotas.some(quota => quota.rateLimitType !== 'request_activity') && (
        <details><summary className="cursor-pointer text-xs text-muted-foreground">Manage Ollama usage connection</summary>
          <OllamaUsageSetupPanel setup={profile.ollamaSetup} connected={Boolean(profile.accountLabel)} retry={retry} loading={busy} />
        </details>
      )}
      {profile.providerType === 'ollama' && !profile.error && profile.quotas.some(quota => quota.rateLimitType !== 'request_activity') && (
        <p role="status" className="text-xs text-emerald-600 dark:text-emerald-400">Connected — showing the last reported cloud usage.</p>
      )}
    </div>
  )
}

/**
 * Full-size placeholder shown while the first usage response is in flight, so the
 * dialog keeps the same shape (provider grid + detail pane) instead of popping
 * from a small spinner to the full layout.
 */
function UsageModalSkeleton() {
  return (
    <div
      className="flex min-h-0 flex-1 flex-col gap-5 overflow-hidden"
      aria-busy="true"
      data-testid="usage-modal-loading"
    >
      <span className="sr-only">Loading provider limits…</span>
      <div className="grid grid-cols-2 gap-2 sm:grid-cols-3" aria-hidden="true">
        {[0, 1, 2].map((index) => (
          <div key={index} className="flex items-center gap-2 rounded-lg border p-2.5">
            <div className="h-[17px] w-[17px] shrink-0 animate-pulse rounded bg-muted" />
            <span className="min-w-0 flex-1 space-y-1.5">
              <span className="block h-3.5 w-full max-w-[7rem] animate-pulse rounded bg-muted" />
              <span className="block h-3 w-full max-w-[5rem] animate-pulse rounded bg-muted" />
            </span>
            <div className="h-3 w-7 shrink-0 animate-pulse rounded bg-muted" />
          </div>
        ))}
      </div>

      <div className="space-y-4" aria-hidden="true">
        <div className="flex items-start justify-between gap-2">
          <div className="space-y-1.5">
            <div className="h-4 w-28 animate-pulse rounded bg-muted" />
            <div className="h-3.5 w-44 animate-pulse rounded bg-muted" />
          </div>
          <div className="h-6 w-14 animate-pulse rounded-full bg-muted" />
        </div>
        <div className="space-y-4 rounded-lg border p-4">
          {[0, 1, 2].map((index) => (
            <div key={index} className="space-y-1.5">
              <div className="flex items-center justify-between gap-3">
                <div className="h-4 w-28 animate-pulse rounded bg-muted" />
                <div className="h-4 w-16 animate-pulse rounded bg-muted" />
              </div>
              <div className="h-2 w-full animate-pulse rounded-full bg-muted" />
              <div className="h-3 w-40 animate-pulse rounded bg-muted" />
            </div>
          ))}
        </div>
      </div>

      <div className="h-3 w-32 animate-pulse rounded bg-muted" aria-hidden="true" />
    </div>
  )
}

const emptyRefreshingProfiles: ReadonlySet<string> = new Set()

export function UsageModal({ open, onOpenChange }: { open: boolean; onOpenChange: (open: boolean) => void }) {
  const token = getAuthToken()
  const summary = useSyncExternalStore(subscribeUsageSummary, getUsageSummary, () => null)
  const refreshingProfiles = useSyncExternalStore(subscribeUsageSummary, getRefreshingUsageProfiles, () => emptyRefreshingProfiles)
  const [loading, setLoading] = useState(false)
  const [refreshing, setRefreshing] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [selectedDeviceId, setSelectedDeviceId] = useState('gateway')
  const [selectedProfiles, setSelectedProfiles] = useState<Record<string, string>>({})
  const [activeSection, setActiveSection] = useState<'providers' | 'chat'>('providers')
  const [chatRefreshNonce, setChatRefreshNonce] = useState(0)
  const [chatLoading, setChatLoading] = useState(false)

  const load = useCallback(async (force = true, quiet = false) => {
    if (!getAuthToken()) return
    if (!quiet) {
      setError(null)
      setLoading(!getUsageSummary())
      if (force) setRefreshing(true)
    }
    try { await refreshUsageSummary(force) }
    catch (error) {
      if (!quiet) setError(error instanceof Error ? error.message : 'Failed to load provider usage')
    } finally {
      if (!quiet) {
        setLoading(false)
        if (force) setRefreshing(false)
      }
    }
  }, [])

  // Warm the shared cache on user activity and after a chat turn changes usage.
  useEffect(() => {
    if (!token) return
    const refresh = () => {
      if (document.visibilityState === 'visible' && navigator.onLine) void load(false, true)
    }
    refresh()
    const unsubscribe = subscribeGatewayEvents(['session.streaming'], ({ payload }) => {
      if ((payload as { streaming?: boolean } | undefined)?.streaming === false) refresh()
    })
    document.addEventListener('visibilitychange', refresh)
    window.addEventListener('online', refresh)
    window.addEventListener('pointerdown', refresh, { passive: true })
    window.addEventListener('keydown', refresh)
    window.addEventListener('wheel', refresh, { passive: true })
    return () => {
      unsubscribe()
      document.removeEventListener('visibilitychange', refresh)
      window.removeEventListener('online', refresh)
      window.removeEventListener('pointerdown', refresh)
      window.removeEventListener('keydown', refresh)
      window.removeEventListener('wheel', refresh)
    }
  }, [token, load])

  useEffect(() => {
    if (open) void load(false)
  }, [open, token, load])

  const profiles = summary?.profiles ?? []
  const devices = new Map<string, { name: string; profiles: UsageProfile[] }>()
  devices.set('gateway', { name: 'Gateway', profiles: [] })
  for (const profile of profiles) {
    const remote = profile.locationLabel === 'Remote profile'
    const nodeId = profile.nodeId ?? (remote ? 'remote' : 'gateway')
    const device = devices.get(nodeId) ?? { name: profile.nodeName ?? (remote ? 'Remote' : nodeId), profiles: [] }
    device.profiles.push(profile)
    devices.set(nodeId, device)
  }
  if (!devices.get('gateway')?.profiles.length) devices.delete('gateway')
  const deviceId = devices.has(selectedDeviceId) ? selectedDeviceId : devices.keys().next().value
  const busy = loading || refreshing
  const refreshBusy = activeSection === 'chat' ? chatLoading : busy
  const isRefreshing = activeSection === 'chat' ? chatLoading : refreshing

  const renderDeviceUsage = (id: string, device: { name: string; profiles: UsageProfile[] }) => {
    const selected = device.profiles.find((profile) => profile.id === selectedProfiles[id]) ?? device.profiles[0]!
    return (
      <>
        {error && (
          <p role="status" className="rounded-md bg-destructive/10 px-2 py-1 text-xs text-destructive">
            {error}
          </p>
        )}
        <div className="grid grid-cols-2 gap-2 sm:grid-cols-3">
          {device.profiles.map((profile) => {
            // Same resolution as the provider selector: bundled brand
            // glyph first, then the registry logo, then the generic
            // fallback — so future providers icon correctly here too.
            const { icon: Icon, remoteIconUrl } = resolveProviderIcon(profile.providerType, profile.iconUrl)
            const active = profile.id === selected.id
            const profileRefreshing = refreshingProfiles.has(profile.id)
            const bestPercent = Math.max(
              -1,
              ...profile.quotas
                .map((quota) => quota.utilization)
                .filter((value): value is number => value != null),
            )
            // A workspace can be blocked while its windows are below 100%
            // (e.g. exhausted credits), so the stored status is authoritative.
            const exhausted = profile.quotas.some((quota) => quota.status === 'rejected')
            return (
              <button
                type="button"
                key={profile.id}
                aria-pressed={active}
                aria-busy={profileRefreshing || undefined}
                onClick={() => setSelectedProfiles(previous => ({ ...previous, [id]: profile.id }))}
                className={`flex items-center gap-2 rounded-lg border p-2.5 text-left transition-colors ${
                  active ? 'border-primary bg-primary/5' : 'hover:bg-muted/50'
                }`}
              >
                <span aria-hidden="true">
                  {remoteIconUrl
                    ? <RemoteProviderLogo url={remoteIconUrl} className="size-[17px] shrink-0" />
                    : <Icon size={17} className="shrink-0" />}
                </span>
                <span className="min-w-0 flex-1">
                  <span className="block truncate text-sm font-medium">{profile.providerLabel}</span>
                  <span className="block truncate text-xs text-muted-foreground">{profile.profileLabel}</span>
                </span>
                {profileRefreshing ? (
                  <Loader2
                    aria-hidden="true"
                    data-testid="usage-profile-spinner"
                    className="h-3.5 w-3.5 shrink-0 animate-spin text-muted-foreground"
                  />
                ) : exhausted ? (
                  <span className="shrink-0 rounded-full bg-red-500/10 px-1.5 py-0.5 text-xs font-medium text-red-600 dark:text-red-400">
                    Full
                  </span>
                ) : bestPercent >= 0 && (
                  <span className="text-xs tabular-nums text-muted-foreground">
                    {Math.round(bestPercent * 100)}%
                  </span>
                )}
                {!profileRefreshing && profile.error && (
                  <TooltipHint content={isCodexUnavailable(profile) ? 'Couldn’t reach Codex.' : profile.error}>
                    <span className="shrink-0 text-amber-600 dark:text-amber-400">
                      <CircleAlert aria-hidden="true" className="size-3.5" />
                      <span className="sr-only">Refresh issue</span>
                    </span>
                  </TooltipHint>
                )}
              </button>
            )
          })}
        </div>

        <ProfileUsage key={selected.id} profile={selected} retry={load} busy={busy} refreshing={refreshingProfiles.has(selected.id)} />

        <p aria-live="polite" className="flex items-center gap-1.5 text-[11px] text-muted-foreground">
          {refreshing ? (
            <>
              <Loader2 aria-hidden="true" className="h-3 w-3 shrink-0 animate-spin" />
              Refreshing providers…
            </>
          ) : <>Last checked {formatDateTime(summary?.generatedAt ?? null)}</>}
        </p>
      </>
    )
  }

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="flex max-h-[92dvh] min-h-[min(26rem,92dvh)] flex-col gap-2 overflow-hidden p-4 sm:max-w-2xl sm:p-6">
        <DialogHeader className="text-left">
          <div className="flex min-h-6 flex-wrap items-center justify-between gap-1">
            <div>
              <DialogTitle>Usage</DialogTitle>
              <DialogDescription className="sr-only">
                Subscription limits and chat token history.
              </DialogDescription>
            </div>
            <Button
              type="button"
              size="panel"
              variant="ghost"
              onClick={() => activeSection === 'chat' ? setChatRefreshNonce((n) => n + 1) : void load()}
              disabled={refreshBusy}
              className="-my-2 text-muted-foreground [@media(pointer:fine)]:-my-1"
            >
              <RefreshCw aria-hidden="true" className={refreshBusy ? 'motion-safe:animate-spin' : undefined} />
              {isRefreshing ? 'Refreshing…' : 'Refresh'}
            </Button>
          </div>
        </DialogHeader>

        <Tabs
          value={activeSection}
          onValueChange={(value) => setActiveSection(value as 'providers' | 'chat')}
          className="flex min-h-0 flex-1 flex-col gap-3"
        >
          <div className="shrink-0 overflow-x-auto p-0.5">
            <TabsList aria-label="Usage sections" className="h-auto w-max justify-start [@media(pointer:coarse)]:[&>button]:min-h-11">
              <TabsTrigger value="providers">Provider limits</TabsTrigger>
              <TabsTrigger value="chat">Chat usage</TabsTrigger>
            </TabsList>
          </div>

          <TabsContent value="providers" className="mt-0 min-h-0 flex-1 flex-col gap-4 overflow-hidden data-[state=active]:flex">
            {loading && !summary ? (
              <UsageModalSkeleton />
            ) : error && !summary ? (
              <div className="flex flex-1 flex-col items-center justify-center py-10 text-center">
                <p className="text-sm text-destructive">{error}</p>
                <button className="mt-2 text-sm underline underline-offset-4" onClick={() => void load()}>
                  Retry
                </button>
              </div>
            ) : profiles.length === 0 ? (
              <p className="flex flex-1 items-center justify-center py-10 text-center text-sm text-muted-foreground">
                No provider profiles are configured.
              </p>
            ) : devices.size > 1 ? (
              <Tabs value={deviceId} onValueChange={setSelectedDeviceId} className="flex min-h-0 flex-1 flex-col gap-4">
                <div className="shrink-0 overflow-x-auto p-0.5">
                  <TabsList aria-label="Devices" className="w-max justify-start">
                    {[...devices].map(([id, device]) => (
                      <TabsTrigger key={id} value={id}>{device.name}</TabsTrigger>
                    ))}
                  </TabsList>
                </div>
                {[...devices].map(([id, device]) => (
                  <TabsContent key={id} value={id} className="-mx-1 mt-0 min-h-0 flex-1 flex-col gap-5 overflow-y-auto px-1 py-1 data-[state=active]:flex">
                    {renderDeviceUsage(id, device)}
                  </TabsContent>
                ))}
              </Tabs>
            ) : (
              <div className="-mx-1 flex min-h-0 flex-1 flex-col gap-5 overflow-y-auto px-1 py-1">
                {deviceId && devices.get(deviceId) ? renderDeviceUsage(deviceId, devices.get(deviceId)!) : null}
              </div>
            )}
          </TabsContent>

          <TabsContent value="chat" className="-mx-1 mt-0 min-h-0 flex-1 flex-col gap-4 overflow-y-auto overscroll-contain px-1 py-1 data-[state=active]:flex">
            <ChatUsagePanel
              token={token}
              profiles={profiles}
              refreshNonce={chatRefreshNonce}
              onLoadingChange={setChatLoading}
            />
          </TabsContent>
        </Tabs>
      </DialogContent>
    </Dialog>
  )
}
