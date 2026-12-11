import type { ProviderId } from '@/lib/agents-api'

/** Minimal model shape needed to render favorites (subset of ModelDef). */
export type FavoriteModelDef = {
  id: string
  name: string
}

/**
 * Model favorites and recents are stored on the gateway (user settings), so a
 * pick made on one device shows up on every other device. localStorage below is
 * only a fallback for signed-out sessions and a seed for the first sync.
 */
export type ModelFavorite = {
  provider: ProviderId
  modelId: string
}

/** A recently picked model plus the epoch-millisecond time it was last used. */
export type ModelRecent = ModelFavorite & {
  at: number
}

/** How many recent picks the picker keeps. */
export const MAX_MODEL_RECENTS = 8

const STORAGE_KEY = 'jait.modelFavorites'

export function normalizeModelFavorites(value: unknown): ModelFavorite[] {
  return normalizeFavorites(value)
}

export function normalizeModelRecents(value: unknown): ModelRecent[] {
  if (!Array.isArray(value)) return []
  const out: ModelRecent[] = []
  const seen = new Set<string>()
  for (const item of value) {
    if (!item || typeof item !== 'object') continue
    const { provider, modelId, at } = item as { provider?: unknown; modelId?: unknown; at?: unknown }
    if (typeof provider !== 'string' || typeof modelId !== 'string') continue
    const key = `${provider}::${modelId}`
    if (seen.has(key)) continue
    seen.add(key)
    out.push({ provider, modelId, at: typeof at === 'number' && Number.isFinite(at) ? at : 0 })
    if (out.length >= MAX_MODEL_RECENTS) break
  }
  return out
}

function normalizeFavorites(value: unknown): ModelFavorite[] {
  if (!Array.isArray(value)) return []
  const out: ModelFavorite[] = []
  const seen = new Set<string>()
  for (const item of value) {
    if (!item || typeof item !== 'object') continue
    const provider = (item as { provider?: unknown }).provider
    const modelId = (item as { modelId?: unknown }).modelId
    if (typeof provider !== 'string' || typeof modelId !== 'string') continue
    const key = `${provider}::${modelId}`
    if (seen.has(key)) continue
    seen.add(key)
    out.push({ provider, modelId })
  }
  return out
}

export function loadModelFavorites(): ModelFavorite[] {
  try {
    const raw = window.localStorage.getItem(STORAGE_KEY)
    if (!raw) return []
    return normalizeFavorites(JSON.parse(raw))
  } catch {
    return []
  }
}

export function saveModelFavorites(favorites: ModelFavorite[]): void {
  try {
    window.localStorage.setItem(STORAGE_KEY, JSON.stringify(favorites))
  } catch {
    // Ignore quota/serialization failures; favorites are a cosmetic hint.
  }
}

export function modelFavoritesKey(provider: ProviderId, modelId: string): string {
  return `${provider}::${modelId}`
}

export function toggleModelFavorite(
  favorites: ModelFavorite[],
  provider: ProviderId,
  modelId: string,
): ModelFavorite[] {
  const key = modelFavoritesKey(provider, modelId)
  const next = favorites.filter((entry) => modelFavoritesKey(entry.provider, entry.modelId) !== key)
  if (next.length !== favorites.length) return next
  return [...favorites, { provider, modelId }]
}

/** Move a model to the front of the recents list, dropping older duplicates. */
export function pushModelRecent(
  recents: ModelRecent[],
  provider: ProviderId,
  modelId: string,
  at: number,
): ModelRecent[] {
  const key = modelFavoritesKey(provider, modelId)
  const rest = recents.filter((entry) => modelFavoritesKey(entry.provider, entry.modelId) !== key)
  return [{ provider, modelId, at }, ...rest].slice(0, MAX_MODEL_RECENTS)
}

/**
 * Recents of the *currently selected provider*, newest first. Models that are
 * already listed under Favorites are skipped so the two sections stay distinct.
 */
export function selectRecentModels(
  recents: ModelRecent[],
  favorites: ModelFavorite[],
  provider: ProviderId,
  available: Map<string, FavoriteModelDef>,
): FavoriteModelDef[] {
  const favoriteKeys = new Set(
    favorites
      .filter((entry) => entry.provider === provider)
      .map((entry) => modelFavoritesKey(entry.provider, entry.modelId)),
  )
  const out: FavoriteModelDef[] = []
  for (const entry of recents) {
    if (entry.provider !== provider) continue
    if (favoriteKeys.has(modelFavoritesKey(entry.provider, entry.modelId))) continue
    const model = available.get(entry.modelId)
    if (model) out.push(model)
  }
  return out
}

/**
 * Favorites of the *currently selected provider*, in the order they were
 * starred. `available` filters out models the current provider no longer
 * exposes (e.g. removed from the provider's model list).
 */
export function selectFavoriteModels(
  favorites: ModelFavorite[],
  provider: ProviderId,
  available: Map<string, FavoriteModelDef>,
): FavoriteModelDef[] {
  const out: FavoriteModelDef[] = []
  for (const entry of favorites) {
    if (entry.provider !== provider) continue
    const model = available.get(entry.modelId)
    if (model) out.push(model)
  }
  return out
}