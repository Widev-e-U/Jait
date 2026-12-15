import * as React from "react"
import { Slot } from "@radix-ui/react-slot"
import { cva, type VariantProps } from "class-variance-authority"

import { cn } from "@/lib/utils"

const buttonVariants = cva(
  "inline-flex touch-manipulation items-center justify-center gap-2 whitespace-nowrap rounded-lg text-sm font-medium transition-[color,background-color,border-color,box-shadow] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 focus-visible:ring-offset-background disabled:pointer-events-none disabled:opacity-50 [&_svg]:pointer-events-none [&_svg]:size-icon-md [&_svg]:shrink-0",
  {
    variants: {
      variant: {
        default:
          "bg-primary text-primary-foreground hover:bg-primary/95",
        destructive:
          "bg-destructive text-destructive-foreground hover:bg-destructive/95",
        outline:
          "ui-inset-surface border border-input hover:bg-muted/40 hover:text-foreground",
        secondary:
          "bg-muted/60 text-foreground hover:bg-muted",
        ghost: "hover:bg-muted/40 hover:text-foreground",
        selected: "bg-primary/15 text-foreground hover:bg-primary/15",
        link: "text-primary underline-offset-4 hover:underline",
      },
      size: {
        default: "h-11 px-4 py-2 sm:h-9",
        sm: "h-10 px-3 text-sm sm:h-8 sm:text-xs",
        lg: "h-11 px-8 sm:h-10",
        panel: "h-11 gap-1.5 rounded-md px-2 text-xs [@media(pointer:fine)]:h-8",
        "panel-icon": "size-11 rounded-md [@media(pointer:fine)]:size-8",
        icon: "h-11 w-11 sm:[@media(pointer:fine)]:h-9 sm:[@media(pointer:fine)]:w-9",
      },
    },
    defaultVariants: {
      variant: "default",
      size: "default",
    },
  }
)

export interface ButtonProps
  extends React.ButtonHTMLAttributes<HTMLButtonElement>,
    VariantProps<typeof buttonVariants> {
  asChild?: boolean
}

const Button = React.forwardRef<HTMLButtonElement, ButtonProps>(
  ({ className, variant, size, asChild = false, ...props }, ref) => {
    const Comp = asChild ? (Slot as React.ComponentType<React.ComponentPropsWithRef<"button">>) : "button"
    return (
      <Comp
        className={cn(buttonVariants({ variant, size, className }))}
        ref={ref}
        {...props}
      />
    )
  },
)
Button.displayName = "Button"

export { Button, buttonVariants }
