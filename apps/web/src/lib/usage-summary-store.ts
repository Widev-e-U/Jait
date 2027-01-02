import { getAuthToken } from '@/lib/auth-token'
import { getApiUrl } from '@/lib/gateway-url'
import type { UsageSummary } from '@/components/app-shell/usage-modal'

const FRESH_MS = 5 * 60_000
const listeners = new Set<() => void>()
const idleProfiles: ReadonlySet<string> = new Set()
let owner: string | null = null
let summary: UsageSummary | null = null
let refreshingProfiles = idleProfiles
let pending: Promise<void> | null = null
let pendingForce = false
let activeRequest: symbol | null = null
let nextRefreshAt = 0
let failures = 0

function syncOwner() {
  const token = getAuthToken()
  if (token !== owner) {
    owner = token
    summary = null
    refreshingProfiles = idleProfiles
    pending = null
    pendingForce = false
    activeRequest = null
    nextRefreshAt = 0
    failures = 0
  }
  return token
}

export function getUsageSummary(): UsageSummary | null {
  syncOwner()
  return summary
}

export function getRefreshingUsageProfiles(): ReadonlySet<string> {
  syncOwner()
  return refreshingProfiles
}

export function subscribeUsageSummary(listener: () => void) {
  listeners.add(listener)
  return () => { listeners.delete(listener) }
}

function publish() {
  listeners.forEach(listener => listener())
}

type UsageProfile = UsageSummary['profiles'][number]

function latestObservation(profile: UsageProfile) {
  return (profile.quotas ?? []).reduce((latest, quota) => {
    const time = Date.parse(quota.updatedAt)
    return Number.isFinite(time) ? Math.max(latest, time) : latest
  }, -Infinity)
}

function savedProfile(snapshot: UsageProfile, previous?: UsageProfile) {
  if (!previous || previous.providerType !== snapshot.providerType || previous.nodeId !== snapshot.nodeId ||
    previous.accountLabel !== snapshot.accountLabel || snapshot.usageSupported === false) {
    return snapshot
  }
  // Prefer the newest observations while keeping the gateway's current label,
  // connection details and error. OpenRouter spend is never stored on disk.
  const newer = latestObservation(previous) > latestObservation(snapshot)
  return {
    ...snapshot,
    ...(newer && { quotas: previous.quotas }),
    ...(previous.openRouterKeyUsage && !snapshot.openRouterKeyUsage && {
      openRouterKeyUsage: previous.openRouterKeyUsage,
    }),
  }
}

/** Shared by every mounted header/sidebar; the gateway also shares across devices. */
export function refreshUsageSummary(force = false): Promise<void> {
  const token = syncOwner()
  if (!token) return Promise.resolve()
  if (pending && (!force || pendingForce)) return pending
  if (!force && Date.now() < nextRefreshAt) return Promise.resolve()

  // A manual refresh can join individual gateway checks already in flight.
  // Prevent a background summary from overwriting those individual results.
  const requestId = Symbol()
  activeRequest = requestId
  const isCurrent = () => activeRequest === requestId && getAuthToken() === token
  const request = async (mode: string, profileId?: string) => {
    const query = new URLSearchParams({ refresh: mode })
    if (profileId !== undefined) query.set('profileId', profileId)
    const response = await fetch(`${getApiUrl()}/api/provider-usage/summary?${query}`, {
      headers: { Authorization: `Bearer ${token}` },
    })
    if (!response.ok) throw new Error(`Usage request failed (${response.status})`)
    return await response.json() as UsageSummary
  }

  const operation = (async () => {
    try {
      if (force) {
        const snapshot = await request('0')
        if (!isCurrent()) return
        const previous = new Map(summary?.profiles.map(profile => [profile.id, profile]))
        const saved = snapshot.profiles.map(profile => savedProfile(profile, previous.get(profile.id)))
        const profiles = saved.filter(profile => profile.usageSupported !== false &&
          profile.locationLabel !== 'Remote profile' && (profile.nodeId ?? 'gateway') === 'gateway')
        refreshingProfiles = new Set(profiles.map(profile => profile.id))
        summary = {
          generatedAt: summary?.generatedAt ?? snapshot.generatedAt,
          profiles: saved.map(profile => refreshingProfiles.has(profile.id) && profile.error
            ? { ...profile, error: null }
            : profile),
        }
        publish()

        await Promise.all(profiles.map(async profile => {
          let result = profile
          let generatedAt: string | undefined
          try {
            const data = await request('force', profile.id)
            const refreshed = data.profiles.find(candidate => candidate.id === profile.id)
            if (!refreshed) throw new Error('Usage profile was unavailable')
            result = refreshed.error ? savedProfile(refreshed, profile) : refreshed
            generatedAt = data.generatedAt
          } catch (error) {
            result = { ...result, error: error instanceof Error ? error.message : 'Failed to refresh usage' }
          }
          if (!isCurrent() || !summary) return
          const remaining = new Set(refreshingProfiles)
          remaining.delete(profile.id)
          refreshingProfiles = remaining
          summary = {
            generatedAt: generatedAt && generatedAt > summary.generatedAt ? generatedAt : summary.generatedAt,
            profiles: summary.profiles.map(candidate => candidate.id === profile.id ? result : candidate),
          }
          publish()
        }))
      } else {
        if (!summary) {
          try {
            const snapshot = await request('0')
            if (isCurrent()) {
              summary = snapshot
              publish()
            }
          } catch { /* The live request can still succeed. */ }
        }
        if (!isCurrent()) return
        const data = await request('1')
        if (!isCurrent()) return
        const previous = new Map(summary?.profiles.map(profile => [profile.id, profile]))
        summary = {
          ...data,
          profiles: data.profiles.map(profile => profile.error ? savedProfile(profile, previous.get(profile.id)) : profile),
        }
        publish()
      }
      if (isCurrent()) {
        failures = 0
        nextRefreshAt = Date.now() + FRESH_MS
      }
    } catch (error) {
      if (isCurrent()) {
        failures += 1
        nextRefreshAt = Date.now() + Math.min(30 * 60_000, FRESH_MS * 2 ** Math.min(failures, 3))
        throw error
      }
    }
  })()
  pending = operation
  pendingForce = force
  void operation.finally(() => {
    if (pending === operation) {
      pending = null
      pendingForce = false
    }
  }).catch(() => {})
  return operation
}
