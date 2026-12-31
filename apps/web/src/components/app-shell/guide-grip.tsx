import { useLayoutEffect, useRef } from 'react'
import { GripVertical } from 'lucide-react'

function place(host: HTMLElement, x: number, y: number) {
  const clamp = (value: number, max: number) => Math.max(8, Math.min(value, max - 8))
  host.style.left = clamp(x, innerWidth - host.offsetWidth) + 'px'
  host.style.top = clamp(y, innerHeight - host.offsetHeight) + 'px'
  host.style.right = host.style.bottom = 'auto'
  host.style.transform = 'none'
}

export function GuideGrip({ pinned, onStart }: { pinned: boolean; onStart: () => void }) {
  const grip = useRef<HTMLButtonElement>(null)
  const drag = useRef<{ id: number; x: number; y: number } | null>(null)
  const host = () => grip.current?.closest<HTMLElement>('.guide-panel, .guide-bar[data-floating=false]')
  useLayoutEffect(() => {
    const node = host()
    if (!node) return
    const resize = () => {
      if (node.style.left) place(node, node.offsetLeft, node.offsetTop)
    }
    const observer = new ResizeObserver(resize)
    observer.observe(node)
    window.addEventListener('resize', resize)
    return () => {
      observer.disconnect()
      window.removeEventListener('resize', resize)
      for (const prop of ['left', 'top', 'right', 'bottom', 'transform']) node.style.removeProperty(prop)
    }
  }, [])
  return <button type="button" ref={grip} disabled={pinned} aria-label="Drag chat"
    title="Drag chat or use arrow keys"
    className="grid size-10 touch-none select-none place-items-center rounded-lg text-muted-foreground cursor-grab active:cursor-grabbing hover:bg-muted focus-visible:ring-2 disabled:cursor-default disabled:opacity-50"
    onPointerDown={event => {
      const node = host()
      if (!node || !event.isPrimary || event.button !== 0) return
      onStart()
      const box = node.getBoundingClientRect()
      drag.current = { id: event.pointerId, x: event.clientX - box.left, y: event.clientY - box.top }
      event.currentTarget.setPointerCapture(event.pointerId)
    }}
    onPointerMove={event => {
      const node = host()
      const start = drag.current
      if (node && start?.id === event.pointerId) place(node, event.clientX - start.x, event.clientY - start.y)
    }}
    onLostPointerCapture={() => { drag.current = null }}
    onKeyDown={event => {
      const node = host()
      const delta = { ArrowLeft: [-16, 0], ArrowRight: [16, 0], ArrowUp: [0, -16], ArrowDown: [0, 16] }
      if (!node || !Object.hasOwn(delta, event.key)) return
      event.preventDefault()
      onStart()
      const box = node.getBoundingClientRect()
      const [x, y] = delta[event.key as keyof typeof delta]
      place(node, box.left + x, box.top + y)
    }}>
    <GripVertical aria-hidden className="size-5" />
  </button>
}
