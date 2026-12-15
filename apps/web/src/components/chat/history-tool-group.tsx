import { createContext, useContext, useEffect, useRef, useState, type ReactNode } from 'react'

// Avoid mounting groups at the top while Conversation is positioning at the bottom.
export const HistoryPositioned = createContext(true)

// A single loop reply can contain hundreds of cards even on a tiny history page.
// Only delay the initial mount. Never discard an expanded card as new groups arrive.
export function HistoryToolGroup({ defer, children }: { defer: boolean; children: ReactNode }) {
  const positioned = useContext(HistoryPositioned)
  const placeholder = useRef<HTMLButtonElement>(null)
  const [ready, setReady] = useState(!defer)
  useEffect(() => {
    if (ready || !positioned) return
    const element = placeholder.current
    if (!element || typeof IntersectionObserver === 'undefined') {
      setReady(true)
      return
    }
    const observer = new IntersectionObserver(([entry]) => {
      if (entry?.isIntersecting) setReady(true)
    }, { root: element.closest('[data-conversation-scroll]'), rootMargin: '600px 0px' })
    observer.observe(element)
    return () => observer.disconnect()
  }, [ready, defer, positioned])

  if (ready || !defer) return children
  return (
    <button ref={placeholder} type="button" onClick={() => setReady(true)}
      className="my-2 flex h-8 w-full items-center px-2 text-xs text-muted-foreground">
      Show earlier tool calls
    </button>
  )
}
