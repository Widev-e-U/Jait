import * as React from 'react'
import * as PopoverPrimitive from '@radix-ui/react-popover'
import { cn } from '@/lib/utils'

const Popover = PopoverPrimitive.Root

// React 19 compat: Radix types don't resolve children/asChild through the
// Primitive chain with @types/react 19, so we extend manually.
const PopoverTrigger = PopoverPrimitive.Trigger as React.ForwardRefExoticComponent<
  React.ButtonHTMLAttributes<HTMLButtonElement> & {
    asChild?: boolean
    children?: React.ReactNode
  } & React.RefAttributes<HTMLButtonElement>
>

const PopoverAnchor = PopoverPrimitive.Anchor

// React 19 compat: Radix Content types break across different @types/react resolutions.
// Cast to ComponentType<any> to avoid children/ReactNode mismatches.
const RadixContent = PopoverPrimitive.Content as React.ComponentType<any>

function PopoverContent({
  className,
  align = 'center',
  side,
  sideOffset = 4,
  variant = 'default',
  ref,
  children,
  ...props
}: React.HTMLAttributes<HTMLDivElement> & {
  align?: 'start' | 'center' | 'end'
  side?: 'top' | 'right' | 'bottom' | 'left'
  sideOffset?: number
  collisionPadding?: number | Partial<Record<'top' | 'right' | 'bottom' | 'left', number>>
  onOpenAutoFocus?: (event: Event) => void
  onCloseAutoFocus?: (event: Event) => void
  onEscapeKeyDown?: (event: KeyboardEvent) => void
  children?: React.ReactNode
  ref?: React.Ref<HTMLDivElement>
  /**
   * Opt-in t3code-style frosted surface for menu-like popovers (searchable
   * pickers etc.). The default variant is untouched for existing consumers.
   */
  variant?: 'default' | 'glass'
}) {
  return (
    <PopoverPrimitive.Portal>
      <RadixContent
        ref={ref}
        align={align}
        side={side}
        sideOffset={sideOffset}
        className={cn(
          'z-50 w-72 rounded-md border bg-popover p-4 text-popover-foreground shadow-md outline-none',
          'data-[state=open]:animate-in data-[state=closed]:animate-out',
          'data-[state=closed]:fade-out-0 data-[state=open]:fade-in-0',
          'data-[state=closed]:zoom-out-95 data-[state=open]:zoom-in-95',
          'data-[side=bottom]:slide-in-from-top-2 data-[side=left]:slide-in-from-right-2',
          'data-[side=right]:slide-in-from-left-2 data-[side=top]:slide-in-from-bottom-2',
          'motion-reduce:animate-none',
          variant === 'glass' && [
            'dropdown-glass rounded-lg border-border/60',
            'shadow-2xl shadow-black/25 outline-none',
          ],
          className,
        )}
        {...props}
      >
        {children}
      </RadixContent>
    </PopoverPrimitive.Portal>
  )
}

export { Popover, PopoverTrigger, PopoverContent, PopoverAnchor }
