import type { SessionPromptIndexEntry } from '@jait/shared'
import { memo, useCallback, useLayoutEffect, useRef } from 'react'
import { Tooltip, TooltipContent, TooltipProvider, TooltipTrigger } from '@/components/ui/tooltip'

export interface MessageRailEntry {
  key: string | number
  index: number | null
  prompt?: SessionPromptIndexEntry
  clientMessageId?: string
  replacesMessageId?: string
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

export function mergeMessageRailEntries(loaded: MessageRailEntry[], prompts?: readonly SessionPromptIndexEntry[]) {
  // Restart truncates history immediately, before the saved prompt index refreshes.
  const target = loaded.find(entry => entry.replacesMessageId)?.replacesMessageId
  if (target && prompts) {
    const cutoff = prompts.findIndex(prompt => prompt.id === target || prompt.clientMessageId === target)
    if (cutoff >= 0) prompts = prompts.slice(0, cutoff)
  }
  const positions = new Map<string | number, number>()
  prompts?.forEach((prompt, index) => {
    positions.set(prompt.id, index)
    if (prompt.clientMessageId) positions.set(prompt.clientMessageId, index)
  })
  const getPosition = (entry: MessageRailEntry) => positions.get(entry.clientMessageId ?? entry.key) ?? positions.get(entry.key)
  const firstPosition = loaded.find(entry => getPosition(entry) !== undefined)
  let cursor = 0
  let userNumber = 0
  const entries: MessageRailEntry[] = []
  const add = (entry: MessageRailEntry) => entries.push(entry.kind === 'user'
    ? { ...entry, label: `Message ${++userNumber}: ${entry.preview}` }
    : entry)
  const addUnloadedUntil = (end: number) => {
    while (prompts && cursor < end) {
      const prompt = prompts[cursor++]!
      add({ key: prompt.id, index: null, prompt, kind: 'user', label: '', preview: getMessageRailPreview(prompt.preview) })
    }
  }
  addUnloadedUntil(firstPosition ? getPosition(firstPosition)! : prompts?.length ?? 0)
  for (const entry of loaded) {
    const position = getPosition(entry)
    if (position !== undefined) {
      addUnloadedUntil(position)
      cursor = Math.max(cursor, position + 1)
    }
    add(entry)
  }
  addUnloadedUntil(prompts?.length ?? 0)
  return entries
}

function getFocusedTick(scroll: HTMLDivElement) {
  const focused = scroll.ownerDocument.activeElement
  return focused?.parentElement === scroll && focused.matches(':focus-visible') ? focused : null
}

export const ConversationMessageRail = memo(function ConversationMessageRail({ entries, onJump, transcriptToFollow }: {
  entries: readonly MessageRailEntry[]
  onJump: (entry: MessageRailEntry) => void
  transcriptToFollow: HTMLDivElement | null
}) {
  const railRef = useRef<HTMLElement>(null)
  const scrollRef = useRef<HTMLDivElement>(null)
  const hoveredTick = useRef<Element | null>(null)
  const waveTicks = useRef<Element[]>([])

  const setWave = useCallback((center: Element | null) => {
    if ((waveTicks.current[0] ?? null) === center) return
    for (const tick of waveTicks.current) tick.removeAttribute('data-wave')
    waveTicks.current = []
    if (!center) return

    // Only the active tick and its three neighbors on each side need updating.
    center.setAttribute('data-wave', '0')
    waveTicks.current.push(center)
    let before = center.previousElementSibling
    let after = center.nextElementSibling
    for (const distance of ['1', '2', '3']) {
      if (before) {
        before.setAttribute('data-wave', distance)
        waveTicks.current.push(before)
        before = before.previousElementSibling
      }
      if (after) {
        after.setAttribute('data-wave', distance)
        waveTicks.current.push(after)
        after = after.nextElementSibling
      }
    }
  }, [])

  useLayoutEffect(() => {
    const scroll = scrollRef.current
    if (!scroll) return
    if (hoveredTick.current?.parentElement !== scroll) hoveredTick.current = null
    // A changed entry list can move ticks into or out of the active wave.
    setWave(null)
    setWave(hoveredTick.current ?? getFocusedTick(scroll))
  }, [entries, setWave])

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

  useLayoutEffect(() => {
    const scroll = scrollRef.current
    if (!scroll || !transcriptToFollow) return

    const scrollToLatest = () => {
      // Leave keyboard focus in view while the user navigates the markers.
      if (!getFocusedTick(scroll)) scroll.scrollTop = scroll.scrollHeight
    }

    scrollToLatest()
    transcriptToFollow.addEventListener('scroll', scrollToLatest, { passive: true })
    const observer = new ResizeObserver(scrollToLatest)
    observer.observe(scroll)
    return () => {
      transcriptToFollow.removeEventListener('scroll', scrollToLatest)
      observer.disconnect()
    }
  }, [entries.length, transcriptToFollow])

  return (
    <nav ref={railRef} className="chat-message-rail" aria-label="Chat message navigation">
      <div
        ref={scrollRef}
        className="chat-message-rail-scroll"
        onPointerOver={event => {
          if (event.pointerType === 'touch') return
          const tick = event.target instanceof Element ? event.target.closest('.chat-message-rail-tick') : null
          hoveredTick.current = tick
          setWave(tick ?? getFocusedTick(event.currentTarget))
        }}
        onPointerLeave={event => {
          if (event.pointerType === 'touch') return
          hoveredTick.current = null
          setWave(getFocusedTick(event.currentTarget))
        }}
        onFocus={event => setWave(hoveredTick.current ?? getFocusedTick(event.currentTarget))}
        onBlur={() => setWave(hoveredTick.current)}
      >
        {entries.map(entry => (
          // Each marker waits independently, even when moving straight from an open preview.
          <TooltipProvider key={entry.key} delayDuration={200} skipDelayDuration={0} disableHoverableContent>
            <Tooltip>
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
          </TooltipProvider>
        ))}
      </div>
    </nav>
  )
})
