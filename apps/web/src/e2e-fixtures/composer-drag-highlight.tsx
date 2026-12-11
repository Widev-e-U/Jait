import { useState } from 'react'
import { createRoot } from 'react-dom/client'
import { PromptInput } from '@/components/chat/prompt-input'
import { getChatComposerActiveFrameClassName } from '@/components/chat/message-edit-layout'
import { ChatComposerSurface } from '@/components/chat/chat-composer-surface'
import { ConfirmDialogProvider } from '@/components/ui/confirm-dialog'
import { TooltipProvider } from '@/components/ui/tooltip'
import '@/index.css'

/**
 * Mirrors the production chat composer: a `merged` PromptInput inside a bordered
 * frame that owns the focus (and drag-over) highlight.
 */
function Harness() {
  const [value, setValue] = useState('')

  return (
    <TooltipProvider>
      <ConfirmDialogProvider>
        <div data-testid="fixture-shell" className="flex h-screen w-full flex-col bg-background">
          <div className="flex-1 overflow-auto p-6">
            <div className="mx-auto w-full max-w-3xl space-y-6 text-sm">
              <p className="text-muted-foreground">Drag the file below onto the composer.</p>
              <div
                data-testid="fixture-drag-source"
                draggable
                onDragStart={(event) => {
                  event.dataTransfer.setData('text/jait-file', JSON.stringify({ path: 'apps/web/src/App.tsx', name: 'App.tsx' }))
                  event.dataTransfer.setData('text/plain', 'App.tsx')
                  event.dataTransfer.effectAllowed = 'copy'
                }}
                className="inline-flex w-fit cursor-grab items-center gap-2 rounded-md border bg-card px-3 py-2 font-mono text-xs shadow-sm"
              >
                App.tsx
              </div>
            </div>
          </div>
          <ChatComposerSurface>
            <div data-testid="fixture-composer-column" className="mx-auto w-full max-w-3xl px-4">
              <div
                data-testid="fixture-composer-frame"
                className={`rounded-2xl border bg-background dark:bg-card overflow-hidden ${getChatComposerActiveFrameClassName()}`}
              >
                <PromptInput
                  merged
                  value={value}
                  onChange={setValue}
                  onSubmit={() => {}}
                  placeholder="Message Jait"
                />
              </div>
            </div>
          </ChatComposerSurface>
        </div>
      </ConfirmDialogProvider>
    </TooltipProvider>
  )
}

const mount = document.createElement('div')
document.body.replaceChildren(mount)
createRoot(mount).render(<Harness />)
