import { useCallback, useState, type ComponentProps, type ComponentPropsWithoutRef } from 'react'
import type { ExtraProps } from 'react-markdown'
import { getChatImageSource, resolveChatImageUrl } from '@/lib/chat-image-url'
import { useGatewayImage } from '@/hooks/useGatewayImage'
import { ChatImageConsent } from './chat-image-consent'
import { LoadingIndicator } from '@/components/ui/loading-state'
import { ExpandableImage } from './image-viewer'

// React Markdown mounts these renderers as components. Keep the same component
// when a reply finishes so an open viewer and its consent survive the update.
export function useChatMarkdownImage(sessionId?: string | null) {
  return useCallback(function MarkdownImage({ src, node: _node, ref: _ref, ...props }: ComponentProps<'img'> & ExtraProps) {
    const image = typeof src === 'string' ? getChatImageSource(resolveChatImageUrl(src, undefined, sessionId)) : null
    return <ChatImagePreview key={image?.src} source={image?.src ?? null} externalHost={image?.externalHost} {...props} />
  }, [sessionId])
}

function ChatImagePreview({ source, externalHost, alt, ...props }: Omit<ComponentPropsWithoutRef<'img'>, 'src'> & {
  source: string | null
  externalHost?: string
}) {
  const [requested, setRequested] = useState(false)
  const { src: displaySrc, failed } = useGatewayImage(externalHost && !requested ? null : source)
  if (externalHost && !requested) {
    return <ChatImageConsent host={externalHost} alt={alt} onLoad={() => setRequested(true)} />
  }
  const unavailable = <span className="inline-flex rounded-md border border-dashed border-border/70 px-2 py-1 text-xs text-muted-foreground">image unavailable</span>
  if (!source || failed) return unavailable
  if (!displaySrc) {
    return <span role="status" className="inline-flex items-center gap-2 text-xs text-muted-foreground"><LoadingIndicator /> Loading image…</span>
  }
  return <ExpandableImage {...props} src={displaySrc} alt={alt} loading="lazy"
    triggerClassName="w-full rounded-xl border border-border/60 bg-muted/20"
    className="max-h-[28rem] w-full bg-background/80 object-contain" fallback={unavailable} />
}
