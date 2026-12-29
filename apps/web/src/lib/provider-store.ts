/**
 * Shared provider snapshot store.
 *
 * Every screen that needs "which providers exist and where do they run" reads
 * from here. Previously the chat selectors, the settings page and the
 * automation hook each fetched `/api/providers` on their own schedule with
 * their own caches, so two panels could disagree about the same provider and a
 * project switch triggered several redundant probes.
 *
 * One store, one in-flight request, one cache:
 *  - `refreshProviders()` serves the shared cache when it is still warm.
 *  - `refreshProviders({ fresh: true })` forces a server-side re-probe, rate
 *    limited because probing spawns provider CLIs on the gateway.
 *  - node changes trigger a live read, even if a probe is still running.
 */

import { agentsApi, type ProviderInfo, type RemoteProviderInfo } from './agents-api'
import { getAuthToken } from './auth-token'
import { subscribeGatewayEvents } from './gateway-events'

export interface ProviderSnapshot {
  providers: ProviderInfo[]
  remoteProviders: RemoteProviderInfo[]
  /** True once a response has been received at least once. */
  loaded: boolean
  loading: boolean
  error: string | null
}

/** A cached snapshot older than this is refreshed on the next read. */
const STALE_AFTER_MS = 30_000
/** Minimum spacing between forced server-side re-probes (they spawn CLIs). */
const FRESH_PROBE_INTERVAL_MS = 10_000

const EMPTY_SNAPSHOT: ProviderSnapshot = {
  providers: [],
  remoteProviders: [],
  loaded: false,
  loading: false,
  error: null,
}

let snapshot: ProviderSnapshot = EMPTY_SNAPSHOT
let inflight: Promise<ProviderSnapshot> | null = null
let inflightIsFresh = false
let loadedAt = 0
let lastFreshAt = 0

const listeners = new Set<() => void>()
let stopNodeEvents: (() => void) | undefined
let pendingNodeRefresh = false
let retryTimer: ReturnType<typeof setTimeout> | undefined
let failures = 0

// Registry events can include devices outside this account. Only the scoped
// provider response determines which devices and CLI types we can offer.
function onNodesChanged(): void {
  if (inflight) {
    // The device list may already have been read before the event arrived.
    pendingNodeRefresh = true
  } else {
    void refreshProviders({ force: true })
  }
}

function stopListening(): void {
  stopNodeEvents?.()
  stopNodeEvents = undefined
  pendingNodeRefresh = false
  cancelRetry()
  failures = 0
}

function cancelRetry(): void {
  clearTimeout(retryTimer)
  retryTimer = undefined
}

// A cold gateway can outlive the HTTP timeout. Retry while the store has
// subscribers, sharing one timer across every picker and workspace.
function scheduleRetry(probe: boolean): void {
  cancelRetry()
  if (!listeners.size) return
  const delay = Math.min(60_000, (probe ? 16_000 : 2_000) * 2 ** failures++)
  retryTimer = setTimeout(() => {
    retryTimer = undefined
    if (listeners.size) void refreshProviders({ fresh: probe, force: true })
  }, delay)
}

function setSnapshot(next: Partial<ProviderSnapshot>): void {
  snapshot = { ...snapshot, ...next }
  for (const listener of listeners) listener()
}

export function getProviderSnapshot(): ProviderSnapshot {
  return snapshot
}

export function subscribeToProviders(listener: () => void): () => void {
  listeners.add(listener)
  stopNodeEvents ??= subscribeGatewayEvents([
    'node.registry', 'node.updated', 'node.disconnected', 'fs.node-registered', 'fs.node-disconnected',
  ], onNodesChanged)
  return () => {
    listeners.delete(listener)
    if (!listeners.size) stopListening()
  }
}

/**
 * Load providers, reusing the shared cache and any in-flight request.
 *
 * @param fresh Ask the gateway to re-probe provider availability/auth. Opening
 *   a picker uses this; it is throttled so repeated opens do not hammer the
 *   provider CLIs.
 * @param force Bypass the throttle. Use right after a login/logout, where the
 *   answer is known to have just changed.
 */
export function refreshProviders({ fresh = false, force = false } = {}): Promise<ProviderSnapshot> {
  if (!getAuthToken()) return Promise.resolve(snapshot)

  const now = Date.now()
  const freshAllowed = fresh && (force || now - lastFreshAt >= FRESH_PROBE_INTERVAL_MS)
  // An in-flight request satisfies this call when it is at least as thorough.
  if (inflight && (!freshAllowed || inflightIsFresh)) return inflight
  if (!force && !fresh && !inflight && !snapshot.error && snapshot.loaded && now - loadedAt < STALE_AFTER_MS) {
    return Promise.resolve(snapshot)
  }

  cancelRetry()
  pendingNodeRefresh = false
  inflightIsFresh = freshAllowed
  if (freshAllowed) lastFreshAt = now
  setSnapshot({ loading: true })

  const request: Promise<ProviderSnapshot> = (freshAllowed ? agentsApi.listProvidersFresh() : agentsApi.listProvidersLive())
    .then((result) => {
      // Publishing a pre-registration list can reset a valid selection to Gateway.
      if (inflight !== request || pendingNodeRefresh) return
      const needsProbe = result.providers.some(provider =>
        provider.installed && !provider.available && provider.auth?.authenticated !== false)
      loadedAt = needsProbe ? 0 : Date.now()
      if (needsProbe) scheduleRetry(true)
      else failures = 0
      setSnapshot({
        providers: result.providers,
        remoteProviders: result.remoteProviders,
        loaded: true,
        loading: false,
        error: null,
      })
    })
    .catch((error: unknown) => {
      if (inflight !== request || pendingNodeRefresh) return
      scheduleRetry(false)
      setSnapshot({
        loading: false,
        error: error instanceof Error ? error.message : 'Failed to load providers',
      })
    })
    .then(() => {
      // A forced probe can overtake a live read. Only the current request
      // may clear the handle or start the shared follow-up.
      if (inflight !== request) return snapshot
      inflight = null
      inflightIsFresh = false
      if (pendingNodeRefresh && getAuthToken()) return refreshProviders({ force: true })
      // A pending check can be cancelled by signing out or unsubscribing.
      if (snapshot.loading) setSnapshot({ loading: false })
      return snapshot
    })

  inflight = request
  return request
}

/** Drop the cache so the next read re-fetches (provider accounts added/removed). */
export function invalidateProviders(): void {
  loadedAt = 0
  lastFreshAt = 0
}

/** Test seam — resets module state between test cases. */
export function resetProviderStore(): void {
  stopListening()
  snapshot = EMPTY_SNAPSHOT
  inflight = null
  inflightIsFresh = false
  loadedAt = 0
  lastFreshAt = 0
  listeners.clear()
}
