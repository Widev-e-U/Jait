import { ExpandableImage } from '@/components/chat/image-viewer'
import { remarkImageLinks } from '@/lib/remark-image-links'
import { MessageLink } from '@/components/ui/message-link'
import { type ComponentProps } from 'react'
import ReactMarkdown, { type Components } from 'react-markdown'
import remarkGfm from 'remark-gfm'
import { TooltipHint } from '@/components/ui/tooltip'
import { Button } from '@/components/ui/button'
import { cn } from '@/lib/utils'

export function Message({
  className,
  from,
  ...props
}: ComponentProps<'div'> & { from: 'user' | 'assistant' }) {
  return (
    <div
      className={cn(
        'group/message flex w-full',
        from === 'user' ? 'justify-end' : 'justify-start',
        className,
      )}
      data-message-from={from}
      {...props}
    />
  )
}

export function MessageContent({
  className,
  ...props
}: ComponentProps<'div'>) {
  return (
    <div
      className={cn(
        'relative min-w-0 max-w-[min(100%,52rem)] rounded-lg border px-0 py-0',
        'data-[message-from=user]:border-primary/20 data-[message-from=user]:bg-primary/[0.08]',
        'data-[message-from=assistant]:border-transparent data-[message-from=assistant]:bg-transparent',
        className,
      )}
      {...props}
    />
  )
}

export function MessageActions({
  className,
  ...props
}: ComponentProps<'div'>) {
  return <div className={cn('flex items-center gap-1', className)} {...props} />
}

export function MessageAction({
  tooltip,
  label,
  className,
  children,
  ...props
}: ComponentProps<typeof Button> & { tooltip?: string; label?: string }) {
  const button = (
    <Button
      type="button"
      variant="ghost"
      size="icon"
      className={cn('h-7 w-7 rounded-full [&_svg]:h-3.5 [&_svg]:w-3.5', className)}
      {...props}
    >
      {children}
      <span className="sr-only">{label ?? tooltip}</span>
    </Button>
  )

  return (
    <TooltipHint content={tooltip ?? label}>{button}</TooltipHint>
  )
}

export function MessageToolbar({
  className,
  ...props
}: ComponentProps<'div'>) {
  return <div className={cn('mt-3 flex items-center justify-between gap-3', className)} {...props} />
}

const responseComponents: Components = {
  img: ({ src, alt, title }) => typeof src === 'string' && src
    ? <ExpandableImage src={src} alt={alt} title={title} className="max-w-full" />
    : null,
  a: ({ node: _node, ...props }) => <MessageLink {...props} />,
  table: ({ children, ref: _ref, node: _node, ...props }) => (
    <div className="my-0 w-full max-w-full overflow-x-auto">
      <table {...props}>{children}</table>
    </div>
  ),
}

export function MessageResponse({
  className,
  children,
  allowImages = true,
  ...props
}: ComponentProps<'div'> & { allowImages?: boolean }) {
  return (
    <div
      className={cn(
        'prose prose-sm dark:prose-invert max-w-none break-words [overflow-wrap:anywhere] prose-pre:max-w-full prose-pre:overflow-x-auto prose-code:before:content-none prose-code:after:content-none',
        className,
      )}
      {...props}
    >
      <ReactMarkdown
        disallowedElements={allowImages ? undefined : ['img']}
        remarkPlugins={allowImages ? [remarkGfm, remarkImageLinks] : [remarkGfm]}
        components={responseComponents}
      >
        {String(children ?? '')}
      </ReactMarkdown>
    </div>
  )
}
