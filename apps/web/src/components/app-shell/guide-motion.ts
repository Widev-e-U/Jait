import { useRef, type RefObject } from 'react'
import { flushSync } from 'react-dom'

// Snapshot the mounted conversation, never a cloned composer. A skipped transition
// can still run its update callback, so cancellation must revoke the callback too.
export function useGuideMotion(panel: RefObject<HTMLElement | null>, surface: RefObject<HTMLElement | null>) {
  const motion = useRef<ViewTransition | null>(null)
  const fallback = useRef<Animation | null>(null)

  function cancel() {
    fallback.current?.cancel()
    fallback.current = null
    if (!motion.current) return
    motion.current.skipTransition()
    motion.current = null
    delete document.documentElement.dataset.guideMotion
  }

  async function transition(change: () => void, layer: 'move' | 'page' | 'panel' = 'move') {
    cancel()
    const reduced = matchMedia('(prefers-reduced-motion: reduce)').matches
    if (!document.startViewTransition || document.hidden) {
      flushSync(change)
      const element = layer === 'panel' ? panel.current : surface.current ?? panel.current?.lastElementChild
      if (!reduced) fallback.current = element?.animate?.([{ opacity: 0.4 }, { opacity: 1 }], { duration: 150, easing: 'ease-out' }) ?? null
      return
    }
    const root = document.documentElement
    root.dataset.guideMotion = reduced ? 'fade' : layer
    const current = document.startViewTransition(() => {
      if (motion.current === current) flushSync(change)
    })
    motion.current = current
    // A user interruption rejects ready, even if the update was never applied.
    void current.ready.catch(() => {})
    try {
      await current.finished
      if (motion.current !== current) throw new Error('Guidance interrupted. Inspect before continuing.')
    } finally {
      if (motion.current === current) {
        motion.current = null
        delete root.dataset.guideMotion
      }
    }
  }

  return { cancel, motion, transition }
}

type Box = Pick<DOMRect, 'top' | 'left' | 'bottom' | 'right'>

// Leave room for the visible outline, even when a target is close to the panel.
export function overlaps(target: Box, panel: Box) {
  return target.left < panel.right + 8 && target.right > panel.left - 8
    && target.top < panel.bottom + 8 && target.bottom > panel.top - 8
}

export function exposed(element: HTMLElement) {
  const box = element.getBoundingClientRect()
  if (!box.width || !box.height) return false
  const x = box.left + box.width / 2
  const y = box.top + box.height / 2
  return element.contains(document.elementFromPoint(x, y))
}
