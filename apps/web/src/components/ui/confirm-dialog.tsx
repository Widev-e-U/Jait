import { createContext, useCallback, useContext, useEffect, useId, useMemo, useRef, useState, type ReactNode } from 'react'
import { Button } from '@/components/ui/button'
import { Popover, PopoverAnchor, PopoverContent } from '@/components/ui/popover'

export interface ConfirmationAnchor {
  rect: DOMRect
  trigger: HTMLElement | null
}

export function confirmationAnchor(event?: {
  clientX: number
  clientY: number
  detail: number
}, trigger = document.activeElement instanceof HTMLElement ? document.activeElement : null): ConfirmationAnchor {
  const rect = event && event.detail > 0
    ? new DOMRect(event.clientX, event.clientY, 0, 0)
    : trigger && trigger !== document.body
      ? trigger.getBoundingClientRect()
      : new DOMRect(window.innerWidth - 12, 12, 0, 0)
  return { rect, trigger }
}

export function ConfirmationPopover({ anchor, title, description, onDismiss, children, actions }: {
  anchor: ConfirmationAnchor | null
  title: string
  description: ReactNode
  onDismiss: () => void
  children?: ReactNode
  actions: ReactNode
}) {
  const id = useId()
  const virtualRef = useMemo(() => anchor ? { current: { getBoundingClientRect: () => anchor.rect } } : undefined, [anchor])

  return (
    <Popover modal open={anchor !== null} onOpenChange={open => { if (!open) onDismiss() }}>
      {virtualRef && <PopoverAnchor virtualRef={virtualRef} />}
      <PopoverContent
        sideOffset={8}
        collisionPadding={12}
        aria-labelledby={`${id}-title`}
        aria-describedby={`${id}-description`}
        className="z-[70] grid max-h-[var(--radix-popover-content-available-height)] w-80 max-w-[calc(100vw-24px)] gap-3 overflow-y-auto"
        onCloseAutoFocus={event => {
          event.preventDefault()
          if (anchor?.trigger?.isConnected) anchor.trigger.focus({ preventScroll: true })
        }}
      >
        <div className="space-y-1">
          <h2 id={`${id}-title`} className="text-sm font-semibold">{title}</h2>
          <div id={`${id}-description`} className="text-sm text-muted-foreground">{description}</div>
        </div>
        {children}
        <div className="flex flex-wrap justify-end gap-2">{actions}</div>
      </PopoverContent>
    </Popover>
  )
}

export interface ConfirmDialogOptions {
  title?: string
  description: ReactNode
  confirmLabel?: string
  cancelLabel?: string
  variant?: 'default' | 'destructive'
}

interface PendingConfirm extends ConfirmDialogOptions {
  anchor: ConfirmationAnchor
  resolve: (value: boolean) => void
}

const ConfirmDialogContext = createContext<((options: ConfirmDialogOptions) => Promise<boolean>) | null>(null)

export function ConfirmDialogProvider({ children }: { children: ReactNode }) {
  const activeRef = useRef<PendingConfirm | null>(null)
  const interaction = useRef<ConfirmationAnchor | null>(null)
  const queueRef = useRef<PendingConfirm[]>([])
  const [activeId, setActiveId] = useState(0)
  const [active, setActive] = useState<PendingConfirm | null>(null)

  const showNext = useCallback(() => {
    const next = queueRef.current.shift() ?? null
    activeRef.current = next
    setActiveId(id => id + 1)
    setActive(next)
  }, [])

  const resolveActive = useCallback((value: boolean) => {
    const current = activeRef.current
    if (!current) return
    current.resolve(value)
    showNext()
  }, [showNext])

  const confirm = useCallback((options: ConfirmDialogOptions) => (
    new Promise<boolean>((resolve) => {
      const pending: PendingConfirm = { ...options, anchor: interaction.current ?? confirmationAnchor(), resolve }
      if (activeRef.current) {
        queueRef.current.push(pending)
        return
      }
      activeRef.current = pending
      setActive(pending)
    })
  ), [])

  useEffect(() => {
    let clearInteraction: number | undefined
    // Capture before the handler runs, including when a menu item unmounts after selection.
    const rememberInteraction = (event: MouseEvent | KeyboardEvent) => {
      if (event instanceof KeyboardEvent && event.key !== 'Enter' && event.key !== ' ') return
      const trigger = event.target instanceof Element
        ? event.target.closest<HTMLElement>('button, a, [role="button"], [role="menuitem"], [tabindex]')
        : null
      interaction.current = confirmationAnchor(event instanceof MouseEvent ? event : undefined, trigger ?? undefined)
      window.clearTimeout(clearInteraction)
      clearInteraction = window.setTimeout(() => { interaction.current = null }, 0)
    }
    window.addEventListener('click', rememberInteraction, true)
    window.addEventListener('keydown', rememberInteraction, true)
    return () => {
      window.removeEventListener('click', rememberInteraction, true)
      window.removeEventListener('keydown', rememberInteraction, true)
      window.clearTimeout(clearInteraction)
      interaction.current = null
    }
  }, [])

  useEffect(() => () => {
    activeRef.current?.resolve(false)
    for (const pending of queueRef.current) pending.resolve(false)
    queueRef.current = []
    activeRef.current = null
  }, [])

  const value = useMemo(() => confirm, [confirm])

  return (
    <ConfirmDialogContext.Provider value={value}>
      {children}
      {active && <ConfirmationPopover
        key={activeId}
        anchor={active.anchor}
        title={active.title ?? 'Confirm action'}
        description={active.description}
        onDismiss={() => resolveActive(false)}
        actions={<>
          <Button size="sm" variant="outline" onClick={() => resolveActive(false)}>
            {active.cancelLabel ?? 'Cancel'}
          </Button>
          <Button size="sm" variant={active.variant === 'destructive' ? 'destructive' : 'default'} onClick={() => resolveActive(true)}>
            {active.confirmLabel ?? 'Confirm'}
          </Button>
        </>}
      />}
    </ConfirmDialogContext.Provider>
  )
}

export function useConfirmDialog() {
  const context = useContext(ConfirmDialogContext)
  if (!context) {
    throw new Error('useConfirmDialog must be used within a ConfirmDialogProvider')
  }
  return context
}
