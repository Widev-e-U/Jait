import { getApiUrl } from '@/lib/gateway-url'

const SCREENSHOT_PATH = '/api/browser/screenshot'
const IMAGE_FILE_RE = /\.(?:png|jpe?g|gif|webp)$/i

function safeDecode(value: string): string {
  try {
    return decodeURIComponent(value)
  } catch {
    return value
  }
}

function parseUrl(source: string): URL | null {
  try {
    return new URL(source, typeof window === 'undefined' ? undefined : window.location.href)
  } catch {
    return null
  }
}

export function isGatewayScreenshotUrl(source: string, apiUrl = getApiUrl()): boolean {
  const url = parseUrl(source)
  const gateway = parseUrl(apiUrl)
  return !!url && !!gateway && url.origin === gateway.origin && url.pathname === SCREENSHOT_PATH
}

export function getChatImageSource(source: string | null, apiUrl = getApiUrl()): { src: string; externalHost?: string } | null {
  const url = source && parseUrl(source)
  if (!url || url.username || url.password) return null
  if (url.protocol === 'blob:' || url.href.startsWith('data:image/')) return { src: url.href }
  if (url.protocol !== 'http:' && url.protocol !== 'https:') return null
  if (isGatewayScreenshotUrl(url.href, apiUrl)) return { src: url.href }
  return { src: url.href, externalHost: url.host }
}

export function resolveChatImageUrl(src: string, apiUrl = getApiUrl(), sessionId?: string | null): string | null {
  const trimmed = src.trim()
  if (!trimmed) return null

  if (trimmed.startsWith('data:image/') || trimmed.startsWith('blob:')) return trimmed

  const hasNetworkUrl = /^(?:https?:)?\/\//i.test(trimmed)
  if (hasNetworkUrl || trimmed.startsWith(`${SCREENSHOT_PATH}?`) || trimmed.startsWith('/api/dev-proxy/')) {
    const source = hasNetworkUrl ? parseUrl(trimmed)?.href : `${apiUrl}${trimmed}`
    if (!source) return null
    if (!sessionId || !isGatewayScreenshotUrl(source, apiUrl)) return source
    const url = new URL(source)
    if (!url.searchParams.get('sessionId')) url.searchParams.set('sessionId', sessionId)
    return url.href
  }

  // Agents often embed project images as file:// links. The browser cannot
  // load those, but the gateway screenshot route can serve the same path
  // when it stays inside the chat project, so route them through it instead
  // of dropping the image.
  if (/^file:/i.test(trimmed)) {
    const localPath = parseUrl(trimmed)
      ? safeDecode(parseUrl(trimmed)!.pathname)
      : trimmed.replace(/^file:\/\//i, '')
    if (!localPath || !IMAGE_FILE_RE.test(localPath)) return null
    return `${apiUrl}${SCREENSHOT_PATH}?path=${encodeURIComponent(localPath)}${sessionId ? `&sessionId=${encodeURIComponent(sessionId)}` : ''}`
  }

  if (/^[a-z][a-z0-9+.-]*:/i.test(trimmed) || !IMAGE_FILE_RE.test(trimmed)) return null

  return `${apiUrl}${SCREENSHOT_PATH}?path=${encodeURIComponent(trimmed)}${sessionId ? `&sessionId=${encodeURIComponent(sessionId)}` : ''}`
}
