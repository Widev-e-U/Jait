import { memo, useLayoutEffect, useRef } from 'react'
import { Tooltip, TooltipContent, TooltipProvider, TooltipTrigger } from '@/components/ui/tooltip'

export interface MessageRailEntry {
  key: string | number
  index: number
  kind: 'user' | 'notice' | 'error'
  label: string
  preview: string
}

export function getMessageRailPreview(text = ''): string {
  const limit = 320
  const trimmed = text.trimStart()
  const preview = trimmed.slice(0, limit).replace(/\s+/g, ' ').trimEnd()
  if (!preview) return 'Message without text'
  return trimmed.length > limit ? `${preview}…` : preview
}

export const ConversationMessageRail = memo(function ConversationMessageRail({ entries, onJump }: {
  entries: readonly MessageRailEntry[]
  onJump: (entry: MessageRailEntry) => void
}) {
  const railRef = useRef<HTMLElement>(null)

  useLayoutEffect(() => {
    const rail = railRef.current
    if (!rail) return

    const alignToPageCenter = () => {
      const { top, height } = rail.getBoundingClientRect()
      const offset = window.innerHeight / 2 - (top + height / 2)
      // Leave room for a scrollable strip in short or vertically offset panes.
      const maxOffset = Math.max(0, height / 2 - 32)
      rail.style.setProperty('--chat-rail-center-offset', `${Math.max(-maxOffset, Math.min(maxOffset, offset))}px`)
    }

    alignToPageCenter()
    const observer = new ResizeObserver(alignToPageCenter)
    observer.observe(rail, { box: 'border-box' })
    window.addEventListener('resize', alignToPageCenter)
    return () => {
      observer.disconnect()
      window.removeEventListener('resize', alignToPageCenter)
    }
  }, [])

  return (
    <nav ref={railRef} className="chat-message-rail" aria-label="Chat message navigation">
      <div className="chat-message-rail-scroll scrollbar-none">
        <TooltipProvider delayDuration={100} disableHoverableContent>
          {entries.map(entry => (
            <Tooltip key={entry.key}>
              <TooltipTrigger asChild>
                <button
                  type="button"
                  className="chat-message-rail-tick"
                  data-kind={entry.kind}
                  aria-label={entry.label}
                  onClick={() => onJump(entry)}
                >
                  <span aria-hidden="true" />
                </button>
              </TooltipTrigger>
              <TooltipContent side="left" sideOffset={8} className="[font-size:0.9rem] leading-relaxed">
                <span className="block max-w-[min(16rem,45vw)] truncate">{entry.kind === 'user' ? entry.preview : entry.label}</span>
              </TooltipContent>
            </Tooltip>
          ))}
        </TooltipProvider>
      </div>
    </nav>
  )
})
