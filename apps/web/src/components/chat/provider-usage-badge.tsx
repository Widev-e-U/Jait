/** Compact selected-account subscription usage for the chat panel footer. */
import { useSyncExternalStore, useEffect, useState } from 'react'
import { decodeJaitModelId } from '@jait/shared'
import { UsageModal, type UsageSummary } from '@/components/app-shell/usage-modal'
import { TooltipHint } from '@/components/ui/tooltip'
import { getUsageSummary, refreshUsageSummary, subscribeUsageSummary } from '@/lib/usage-summary-store'

export function findUsageProfile(summary: UsageSummary | null, provider: string, model?: string | null) {
  const profiles = summary?.profiles ?? []
  if (provider === 'jait') {
    const backend = model && decodeJaitModelId(model)
    if (!backend) return undefined
    const matching = profiles.filter((profile) => profile.id.startsWith('jait-backend:')
      && profile.id.endsWith(`:${backend.instanceId}`) && profile.providerType === backend.backend)
    return matching.length === 1 ? matching[0] : undefined
  }
  // The selector normally holds an account ID. Never substitute a different
  // account's limits when an exact match has no quota data.
  const exact = profiles.find((profile) => profile.id === provider)
  if (exact) return exact
  // Older selections can contain only a provider type. That is safe only when
  // there is one account of that type.
  const matching = profiles.filter((profile) => profile.providerType === provider)
  return matching.length === 1 ? matching[0] : undefined
}

function percentFor(
  quotas: Array<{ rateLimitType: string; utilization: number | null; windowDurationMins?: number | null }>,
  types: string[],
  windowDurationMins?: number,
): number | null {
  for (const type of types) {
    const quota = quotas.find((q) => q.rateLimitType === type && q.utilization != null)
    if (quota) return Math.round(Math.min(1, Math.max(0, quota.utilization!)) * 100)
  }
  if (windowDurationMins != null) {
    const matching = quotas.filter((q) => q.windowDurationMins === windowDurationMins && q.utilization != null)
    if (matching.length > 0) {
      const worst = Math.max(...matching.map((q) => q.utilization!))
      return Math.round(Math.min(1, Math.max(0, worst)) * 100)
    }
  }
  return null
}

function tone(percent: number): string {
  return percent >= 90 ? 'text-red-500' : percent >= 75 ? 'text-amber-500' : 'text-emerald-500'
}

export function ProviderUsageBadge({ provider, model, compact = false }: { provider: string; model?: string | null; compact?: boolean }) {
  const summary = useSyncExternalStore(subscribeUsageSummary, getUsageSummary, () => null)
  useEffect(() => { if (provider) void refreshUsageSummary().catch(() => {}) }, [provider])
  const [modalOpen, setModalOpen] = useState(false)
  const profile = findUsageProfile(summary, provider, model)
  const isThirdPartyModel = Boolean(model && /\b(claude|opus|sonnet|gpt|o[1-9])\b/i.test(model))
  const isMuse = profile?.providerType === 'muse-code' || profile?.providerType === 'muse'
  const session = isMuse ? percentFor(profile.quotas, ['window']) : percentFor(
    profile?.quotas ?? [],
    isThirdPartyModel ? ['five_hour', '3p-5h', 'gemini-5h'] : ['five_hour', 'gemini-5h', '3p-5h'],
    300,
  )
  const weekly = percentFor(
    profile?.quotas ?? [],
    isThirdPartyModel ? ['seven_day', '3p-weekly', 'gemini-weekly'] : ['seven_day', 'gemini-weekly', '3p-weekly'],
    10_080,
  )
  // Ollama accounts on a balance plan report only a monthly allowance.
  const monthly = percentFor(profile?.quotas ?? [], ['monthly'])
  if (session == null && weekly == null && monthly == null) return null

  return (
    <>
      <TooltipHint content={`Cached provider usage: ${isMuse ? 'S = session limit' : 'D = session (5-hour) limit'}, W = weekly limit, M = monthly limit. Click for details`} side="top">
        <button
          type="button"
          aria-label={`Provider usage: ${session == null ? '' : `session ${session}%`} ${weekly == null ? '' : `weekly ${weekly}%`} ${monthly == null ? '' : `monthly ${monthly}%`}`.trim()}
          onClick={() => setModalOpen(true)}
          className={`flex w-fit shrink-0 cursor-pointer items-center text-2xs tabular-nums text-muted-foreground hover:text-foreground ${compact ? 'min-h-10 flex-col justify-center' : 'gap-2'}`}
        >
          {session != null && <span>{isMuse ? 'S' : 'D'} <span className={tone(session)}>{session}%</span></span>}
          {weekly != null && <span>W <span className={tone(weekly)}>{weekly}%</span></span>}
          {monthly != null && <span>M <span className={tone(monthly)}>{monthly}%</span></span>}
        </button>
      </TooltipHint>
      <UsageModal open={modalOpen} onOpenChange={setModalOpen} />
    </>
  )
}
