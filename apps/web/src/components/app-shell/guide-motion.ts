import { useRef, type RefObject } from 'react'
import { flushSync } from 'react-dom'

// At home the wrapper uses display: contents, so measure the workspace itself.
function bounds(panel: HTMLElement) {
  const box = panel.hasAttribute('data-guide-home') ? panel.lastElementChild : panel
  const { top, left, width, height } = (box ?? panel).getBoundingClientRect()
  return { top: top + 'px', left: left + 'px', width: width + 'px', height: height + 'px' }
}

export function useGuideMotion(panel: RefObject<HTMLDivElement | null>) {
  const motion = useRef<Animation | ViewTransition | null>(null)

  function cancel() {
    if (!motion.current) return
    if ('skipTransition' in motion.current) motion.current.skipTransition()
    else motion.current.cancel()
    motion.current = null
    delete document.documentElement.dataset.guideMotion
  }

  async function transition(change: () => void, layer: 'move' | 'page' | 'panel' = 'move') {
    cancel()
    const reduced = matchMedia('(prefers-reduced-motion: reduce)').matches
    if (reduced || document.hidden || (layer === 'page' && !document.startViewTransition)) {
      flushSync(change)
      return
    }
    const root = document.documentElement
    let current: Animation | ViewTransition
    if (layer === 'page') {
      root.dataset.guideMotion = layer
      // A skipped view transition may still invoke its update callback.
      current = document.startViewTransition(() => {
        if (motion.current === current) flushSync(change)
      })
      void current.ready.catch(() => {})
    } else {
      const chat = panel.current
      const from = chat && bounds(chat)
      flushSync(change)
      if (!chat || !from || panel.current !== chat) return
      const to = bounds(chat)
      root.dataset.guideMotion = layer
      // Animate layout directly so text rewraps at every intermediate width.
      current = chat.animate([from, to], {
        duration: 320, easing: 'cubic-bezier(0.25, 0.1, 0.25, 1)',
      })
    }
    motion.current = current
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
