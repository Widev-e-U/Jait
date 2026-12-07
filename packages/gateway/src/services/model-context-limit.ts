import { createHash } from "node:crypto";

interface ModelRoute {
  backend?: string;
  openaiBaseUrl: string;
  openaiModel: string;
  openaiApiKey: string;
}

interface ObservedContext {
  window: number;
  scale: number;
  expires: number;
}

// Deployments can change limits without changing their model ID. Relearn
// periodically, and scope observations to the route and its credentials.
const observations = new Map<string, ObservedContext>();
const observationLifetimeMs = 60 * 60 * 1000;
const maxObservations = 512;

export function modelContextKey(route: ModelRoute, userId?: string): string {
  return createHash("sha256").update(JSON.stringify([
    route.backend, route.openaiBaseUrl, route.openaiModel, route.openaiApiKey, userId,
  ])).digest("hex");
}

export function observedModelContext(key: string): ObservedContext | undefined {
  const entry = observations.get(key);
  if (entry && entry.expires > Date.now()) return entry;
  observations.delete(key);
}

function positiveTokens(value?: string): number | undefined {
  const count = Number(value?.replaceAll(",", ""));
  return Number.isSafeInteger(count) && count > 0 ? count : undefined;
}

export function contextRejection(status: number, body: string): { window?: number; input?: number } | undefined {
  if (status !== 400 && status !== 413 && status !== 422) return;
  if (!/context[ _-](?:length|window)|(?:prompt|input) (?:is )?too long|too many tokens|maximum number of tokens/i.test(body)) return;
  const window = positiveTokens(body.match(/(?:max(?:imum)? (?:model )?context[ _-](?:length|window)|context window (?:limit|size))\s*(?:is|of|[:=])?\s*([\d,]+)/i)?.[1]);
  const input = positiveTokens(body.match(/(?:contains|resulted in|has)\s+([\d,]+)\s+(?:input|prompt) tokens|([\d,]+)\s+(?:input tokens|in (?:the )?messages)/i)?.slice(1).find(Boolean));
  return { window, input };
}

export function rememberModelContext(key: string, window: number, actualInput?: number, estimatedInput?: number): void {
  const previous = observedModelContext(key);
  const scale = actualInput && estimatedInput ? actualInput / estimatedInput : 1;
  observations.delete(key);
  observations.set(key, {
    window: Math.min(window, previous?.window ?? window),
    scale: Math.max(scale, previous?.scale ?? 1),
    expires: Date.now() + observationLifetimeMs,
  });
  const oldest = observations.keys().next().value;
  if (observations.size > maxObservations && oldest !== undefined) observations.delete(oldest);
}

export function effectiveContextWindow(configured: number, observed?: number): number {
  return configured > 0 ? Math.min(configured, observed ?? configured) : observed ?? 0;
}
