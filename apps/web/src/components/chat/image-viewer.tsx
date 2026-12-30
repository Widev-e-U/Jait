import { useLayoutEffect, useRef, useState, type ComponentPropsWithoutRef, type PointerEvent, type ReactNode } from 'react'
import { Maximize2, Minus, Plus, X } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { Dialog, DialogClose, DialogContent, DialogDescription, DialogTitle, DialogTrigger } from '@/components/ui/dialog'
import { cn } from '@/lib/utils'

type Point = { x: number; y: number }
type View = Point & { scale: number }
const initialView: View = { scale: 1, x: 0, y: 0 }
const viewerImageClass = 'pointer-events-none max-h-full max-w-full shrink-0 object-contain'
type ViewerImage = { src: string; alt: string; preview?: HTMLImageElement }

/** Shared expanded image view. Scale is relative to the image fitted to the viewport. */
export function ZoomableImage({ src, alt, preview, toolbarEnd }: ViewerImage & { toolbarEnd?: ReactNode }) {
  const viewport = useRef<HTMLDivElement>(null)
  const image = useRef<HTMLImageElement>(null)
  const current = useRef<View>(initialView)
  const frame = useRef<number | null>(null)
  const pointers = useRef(new Map<number, Point>())
  const [view, setView] = useState(initialView)
  const [dragging, setDragging] = useState(false)

  // A second <img> can contact a remote host again, even for an identical URL.
  // Move the loaded preview for the lifetime of the dialog, reserving its space.
  useLayoutEffect(() => {
    if (!preview) return
    const placeholder = document.createElement('span')
    placeholder.className = 'block'
    placeholder.style.width = `${preview.offsetWidth}px`
    placeholder.style.height = `${preview.offsetHeight}px`
    const originalClass = preview.className
    const originalTransform = preview.style.transform
    preview.replaceWith(placeholder)
    preview.className = viewerImageClass
    viewport.current!.append(preview)
    image.current = preview
    return () => {
      preview.className = originalClass
      preview.style.transform = originalTransform
      placeholder.replaceWith(preview)
      image.current = null
    }
  }, [preview])

  useLayoutEffect(() => {
    if (image.current) image.current.style.transform = `translate(${view.x}px, ${view.y}px) scale(${view.scale})`
  }, [preview, view])

  function update(next: View) {
    const area = viewport.current
    const img = image.current
    if (area && img) {
      const limitX = Math.max(0, (img.offsetWidth * next.scale - area.clientWidth) / 2)
      const limitY = Math.max(0, (img.offsetHeight * next.scale - area.clientHeight) / 2)
      next = { ...next, x: Math.max(-limitX, Math.min(limitX, next.x)), y: Math.max(-limitY, Math.min(limitY, next.y)) }
    }
    const previous = current.current
    if (previous.scale === next.scale && previous.x === next.x && previous.y === next.y) return
    current.current = next
    // Keep input calculations current while committing at most once per frame.
    frame.current ??= requestAnimationFrame(() => {
      frame.current = null
      setView(current.current)
    })
  }

  function zoom(factor: number, anchor: Point = { x: 0, y: 0 }, movement: Point = { x: 0, y: 0 }) {
    const old = current.current
    const scale = Math.max(1, Math.min(16, old.scale * factor))
    const ratio = scale / old.scale
    update({ scale, x: anchor.x - (anchor.x - old.x) * ratio + movement.x, y: anchor.y - (anchor.y - old.y) * ratio + movement.y })
  }

  function local(clientX: number, clientY: number): Point {
    const rect = viewport.current!.getBoundingClientRect()
    return { x: clientX - rect.left - rect.width / 2, y: clientY - rect.top - rect.height / 2 }
  }

  useLayoutEffect(() => {
    const area = viewport.current!
    // A native non-passive listener prevents page scrolling and browser trackpad zoom.
    const wheel = (event: WheelEvent) => {
      event.preventDefault()
      const delta = event.deltaY * (event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? area.clientHeight : 1)
      zoom(Math.exp(-Math.max(-300, Math.min(300, delta)) * 0.003), local(event.clientX, event.clientY))
    }
    area.addEventListener('wheel', wheel, { passive: false })
    const observer = new ResizeObserver(() => update(initialView))
    observer.observe(area)
    current.current = initialView
    setView(initialView)
    return () => {
      area.removeEventListener('wheel', wheel)
      observer.disconnect()
      if (frame.current !== null) cancelAnimationFrame(frame.current)
      frame.current = null
    }
  }, [src])

  function pointerDown(event: PointerEvent<HTMLDivElement>) {
    if (event.pointerType === 'mouse' && event.button !== 0 && event.button !== 1) return
    event.preventDefault()
    event.currentTarget.setPointerCapture(event.pointerId)
    pointers.current.set(event.pointerId, local(event.clientX, event.clientY))
    setDragging(true)
  }

  function pointerMove(event: PointerEvent<HTMLDivElement>) {
    if (!pointers.current.has(event.pointerId)) return
    const before = [...pointers.current.values()]
    const old = pointers.current.get(event.pointerId)!
    const next = local(event.clientX, event.clientY)
    pointers.current.set(event.pointerId, next)
    const after = [...pointers.current.values()]
    if (before.length === 2) {
      const midpoint = (points: Point[]) => ({ x: (points[0].x + points[1].x) / 2, y: (points[0].y + points[1].y) / 2 })
      const distance = (points: Point[]) => Math.hypot(points[0].x - points[1].x, points[0].y - points[1].y)
      const a = midpoint(before)
      const b = midpoint(after)
      zoom(distance(after) / Math.max(1, distance(before)), a, { x: b.x - a.x, y: b.y - a.y })
    } else if (before.length === 1) {
      update({ ...current.current, x: current.current.x + next.x - old.x, y: current.current.y + next.y - old.y })
    }
  }

  function pointerEnd(event: PointerEvent<HTMLDivElement>) {
    pointers.current.delete(event.pointerId)
    setDragging(pointers.current.size > 0)
  }

  return <>
    <div className="flex shrink-0 flex-wrap items-center gap-1">
      <Button type="button" variant="outline" size="icon" aria-label="Zoom out" disabled={view.scale <= 1} onClick={() => zoom(1 / 1.5)}>
        <Minus aria-hidden="true" />
      </Button>
      <output className="min-w-10 text-center text-xs tabular-nums" aria-label="Image zoom">{Math.round(view.scale * 100)}%</output>
      <Button type="button" variant="outline" size="icon" aria-label="Zoom in" disabled={view.scale >= 16} onClick={() => zoom(1.5)}>
        <Plus aria-hidden="true" />
      </Button>
      <Button type="button" variant="outline" size="sm" className="h-11 max-w-full whitespace-normal px-2 text-xs [@media(pointer:fine)]:h-9" onClick={() => update(initialView)}>
        Reset zoom
      </Button>
      {toolbarEnd}
    </div>
    <div ref={viewport} role="region" aria-label="Image viewport" tabIndex={0}
      className="relative flex min-h-0 flex-1 touch-none select-none items-center justify-center overflow-hidden rounded bg-muted/30 outline-none focus-visible:ring-2 focus-visible:ring-ring"
      style={{ cursor: dragging ? 'grabbing' : 'grab' }}
      onPointerDown={pointerDown} onPointerMove={pointerMove} onPointerUp={pointerEnd} onPointerCancel={pointerEnd} onLostPointerCapture={pointerEnd}
      onMouseDown={(event) => { if (event.button === 1) event.preventDefault() }} onAuxClick={(event) => event.preventDefault()}
      onDoubleClick={() => update(initialView)}
      onKeyDown={(event) => {
        if (event.key === '+' || event.key === '=') zoom(1.5)
        else if (event.key === '-') zoom(1 / 1.5)
        else if (event.key === '0') update(initialView)
        else if (current.current.scale > 1 && event.key.startsWith('Arrow')) update({ ...current.current, x: current.current.x + (event.key === 'ArrowLeft' ? 40 : event.key === 'ArrowRight' ? -40 : 0), y: current.current.y + (event.key === 'ArrowUp' ? 40 : event.key === 'ArrowDown' ? -40 : 0) })
        else return
        event.preventDefault()
      }}>
      {!preview && <img ref={image} src={src} alt={alt} referrerPolicy="no-referrer" draggable={false}
        onLoad={() => update(initialView)} className={viewerImageClass} />}
    </div>
  </>
}

export function ImageViewerContent({ returnFocus, ...props }: ViewerImage & { returnFocus?: HTMLElement }) {
  return <DialogContent
    data-no-message-edit
    onClick={event => event.stopPropagation()}
    onCloseAutoFocus={event => {
      // Composer thumbnails are native nodes inside the editable area, outside DialogTrigger.
      if (!returnFocus?.isConnected) return
      event.preventDefault()
      returnFocus.focus({ preventScroll: true })
    }}
    className="flex h-[92dvh] w-[96vw] max-w-none flex-col gap-1.5 overflow-hidden p-2"
    showCloseButton={false}
  >
    <DialogTitle className="sr-only">{props.alt}</DialogTitle>
    <DialogDescription className="sr-only">Scroll to zoom. Drag to pan. Pinch to zoom on touchscreens.</DialogDescription>
    <ZoomableImage {...props} toolbarEnd={
      <DialogClose asChild>
        <Button type="button" variant="ghost" size="icon" className="ml-auto" aria-label="Close">
          <X aria-hidden="true" />
        </Button>
      </DialogClose>
    } />
  </DialogContent>
}

type ExpandableImageProps = Pick<ComponentPropsWithoutRef<'img'>, 'alt' | 'title' | 'className' | 'loading' | 'onError'> & {
  src: string
  triggerClassName?: string
  triggerLabel?: string
  fallback?: ReactNode
}

/** Use the image source already resolved and authorized by the caller. */
export function ExpandableImage({ src, alt, triggerClassName, triggerLabel, onError, fallback, ...props }: ExpandableImageProps) {
  const [result, setResult] = useState<{ src: string; image: HTMLImageElement | null }>()
  const name = alt?.trim() || 'Image'
  const loadedImage = result?.src === src ? result.image : undefined
  if (loadedImage === null) return fallback ?? <span className="text-xs text-muted-foreground">{name} unavailable</span>

  return <Dialog key={src}>
    <DialogTrigger asChild>
      <button type="button" disabled={!loadedImage} aria-label={triggerLabel ?? (alt?.trim() ? `Expand image ${name}` : 'Expand image')} data-no-message-edit
        className={cn('not-prose relative block min-h-11 min-w-11 max-w-full cursor-zoom-in overflow-hidden rounded-md focus-visible:outline focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring', triggerClassName)}
        onClick={event => event.stopPropagation()}>
        <img {...props} src={src} alt={name} referrerPolicy="no-referrer"
          onLoad={event => setResult({ src, image: event.currentTarget })}
          onError={event => {
            setResult({ src, image: null })
            onError?.(event)
          }} />
        {loadedImage && <span aria-hidden="true" className="pointer-events-none absolute right-2 top-2 rounded-md bg-background/90 p-1.5 text-foreground shadow-sm ring-1 ring-border/60">
          <Maximize2 className="size-icon-md" />
        </span>}
      </button>
    </DialogTrigger>
    <ImageViewerContent src={src} alt={name} preview={/^(?:blob:|data:)/i.test(src) ? undefined : loadedImage} />
  </Dialog>
}
