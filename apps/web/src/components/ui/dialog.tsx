import * as React from "react"
import * as DialogPrimitive from "@radix-ui/react-dialog"
import { X } from "lucide-react"

import { buttonVariants } from "@/components/ui/button"
import { cn } from "@/lib/utils"

const Dialog = DialogPrimitive.Root

const DialogTrigger = DialogPrimitive.Trigger

const DialogPortal = DialogPrimitive.Portal

const DialogClose = DialogPrimitive.Close

const DialogOverlay = React.forwardRef<
  React.ElementRef<typeof DialogPrimitive.Overlay>,
  React.ComponentPropsWithoutRef<typeof DialogPrimitive.Overlay>
>(({ className, ...props }, ref) => (
  <DialogPrimitive.Overlay
    ref={ref}
    className={cn(
      "fixed inset-0 z-50 bg-black/80 motion-overlay",
      className
    )}
    style={{ transform: 'translateZ(0)' }}
    {...props}
  />
))
DialogOverlay.displayName = DialogPrimitive.Overlay.displayName

/**
 * The close affordance is rendered inside `DialogHeader` when a dialog has one, so it lines up
 * with the title instead of floating at a fixed offset. This flag lets the header know whether
 * the surrounding `DialogContent` wants an automatic close button at all.
 */
const DialogCloseEnabledContext = React.createContext(false)

const DialogCloseButton = React.forwardRef<
  React.ElementRef<typeof DialogPrimitive.Close>,
  React.ComponentPropsWithoutRef<typeof DialogPrimitive.Close>
>(({ className, ...props }, ref) => (
  <DialogPrimitive.Close
    ref={ref}
    data-slot="dialog-close"
    className={cn(
      buttonVariants({ variant: "ghost", size: "icon" }),
      "shrink-0 text-muted-foreground",
      className
    )}
    {...props}
  >
    <X className="size-icon-md" />
    <span className="sr-only">Close</span>
  </DialogPrimitive.Close>
))
DialogCloseButton.displayName = "DialogCloseButton"

function containsDialogHeader(node: React.ReactNode): boolean {
  let found = false
  React.Children.forEach(node, (child) => {
    if (found || !React.isValidElement(child)) return
    if (child.type === DialogHeader) {
      found = true
      return
    }
    if (child.type === React.Fragment) {
      found = containsDialogHeader((child.props as { children?: React.ReactNode }).children)
    }
  })
  return found
}

const DialogContent = React.forwardRef<
  React.ElementRef<typeof DialogPrimitive.Content>,
  React.ComponentPropsWithoutRef<typeof DialogPrimitive.Content> & {
    layout?: "center" | "sheet"
    showCloseButton?: boolean
    overlayClassName?: string
  }
>(({ className, children, layout = "center", showCloseButton = true, overlayClassName, ...props }, ref) => {
  // A header renders its own close button in flow, so only fall back to the floating one when
  // the dialog has no header (or a header still composes its own layout).
  const headerProvidesClose = React.useMemo(() => containsDialogHeader(children), [children])
  return (
    <DialogPortal>
      <DialogOverlay className={overlayClassName} />
      <DialogPrimitive.Content
        ref={ref}
        className={cn(
          "fixed left-[50%] top-[50%] z-50 grid w-full max-w-lg translate-x-[-50%] translate-y-[-50%] ui-inset-surface gap-4 rounded-2xl border p-6 shadow-lg motion-overlay",
          layout === "sheet" && "bottom-0 top-auto translate-y-0 rounded-b-none sm:bottom-auto sm:top-1/2 sm:-translate-y-1/2 sm:rounded-b-xl",
          className
        )}
        {...props}
      >
        <DialogCloseEnabledContext.Provider value={showCloseButton}>
          {children}
        </DialogCloseEnabledContext.Provider>
        {showCloseButton && !headerProvidesClose && (
          <DialogCloseButton className="absolute right-2 top-2" />
        )}
      </DialogPrimitive.Content>
    </DialogPortal>
  )
})
DialogContent.displayName = DialogPrimitive.Content.displayName

const DialogHeader = ({
  className,
  children,
  closeButton = true,
  ...props
}: React.HTMLAttributes<HTMLDivElement> & {
  /** Set to false to hide the automatic close button for this header. */
  closeButton?: boolean
}) => {
  const closeEnabled = React.useContext(DialogCloseEnabledContext)
  const showClose = closeButton && closeEnabled
  const childArray = React.Children.toArray(children).filter(Boolean)
  // A header holding just a title is a single line, so the close button can be centered on the
  // whole block. Anything taller (description, action row, custom markup) anchors the button to
  // the title's first line instead, so it stays in the top-right corner.
  const singleLine =
    childArray.length === 0 ||
    (childArray.length === 1 &&
      React.isValidElement(childArray[0]) &&
      childArray[0].type === DialogTitle)
  return (
    <div
      className={cn(
        "dialog-header flex gap-3 text-center sm:text-left",
        singleLine ? "items-center" : "items-start",
        className
      )}
      {...props}
    >
      <div className="min-w-0 flex-1 space-y-1.5">{children}</div>
      {showClose &&
        (singleLine ? (
          <DialogCloseButton className="-my-1.5 -mr-1.5" />
        ) : (
          // One title line tall, so the button's centre matches the title's first-line centre
          // regardless of the button's own (touch-target) height.
          <div className="flex h-6 shrink-0 items-center justify-center">
            <DialogCloseButton className="-mr-1.5" />
          </div>
        ))}
    </div>
  )
}
DialogHeader.displayName = "DialogHeader"

const DialogFooter = ({
  className,
  ...props
}: React.HTMLAttributes<HTMLDivElement>) => (
  <div
    className={cn(
      "flex flex-col-reverse gap-2 sm:flex-row sm:justify-end sm:gap-0 sm:space-x-2",
      className
    )}
    {...props}
  />
)
DialogFooter.displayName = "DialogFooter"

const DialogTitle = React.forwardRef<
  React.ElementRef<typeof DialogPrimitive.Title>,
  React.ComponentPropsWithoutRef<typeof DialogPrimitive.Title>
>(({ className, ...props }, ref) => (
  <DialogPrimitive.Title
    ref={ref}
    className={cn(
      "section-title tracking-tight",
      className
    )}
    {...props}
  />
))
DialogTitle.displayName = DialogPrimitive.Title.displayName

const DialogDescription = React.forwardRef<
  React.ElementRef<typeof DialogPrimitive.Description>,
  React.ComponentPropsWithoutRef<typeof DialogPrimitive.Description>
>(({ className, ...props }, ref) => (
  <DialogPrimitive.Description
    ref={ref}
    className={cn("text-sm text-muted-foreground", className)}
    {...props}
  />
))
DialogDescription.displayName = DialogPrimitive.Description.displayName

export {
  Dialog,
  DialogPortal,
  DialogOverlay,
  DialogTrigger,
  DialogClose,
  DialogContent,
  DialogHeader,
  DialogFooter,
  DialogTitle,
  DialogDescription,
}
