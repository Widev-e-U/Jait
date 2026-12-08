import type { ReactNode } from 'react'

import { cn } from '@/lib/utils'
import { getChatColumnClassName } from './message-edit-layout'

interface ChatComposerSurfaceProps {
  children: ReactNode
  className?: string
}

/** Plain footer for chat history, send target, and new chat controls. */
export function ChatComposerSurface({ children, className }: ChatComposerSurfaceProps) {
  return (
    <footer
      data-chat-composer-surface="true"
      className={cn(
        // No horizontal padding here: callers sit flush on the shared chat
        // column edge and PromptInput insets its own text, so the box lines up
        // with the transcript gutter instead of drifting inward by a few px.
        'py-1',
        className,
      )}
    >
      {children}
    </footer>
  )
}

/** Compact footer used by room conversations. The editor remains owned by the caller. */
export function ConversationComposer({ children, className }: ChatComposerSurfaceProps) {
  return <ChatComposerSurface className={cn('shrink-0 px-3 pb-3', className)}>
    <div data-conversation-composer className={getChatColumnClassName('relative')}>
      {children}
    </div>
  </ChatComposerSurface>
}
