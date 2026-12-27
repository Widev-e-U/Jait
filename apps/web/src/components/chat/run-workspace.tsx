import { lazy, Suspense, useCallback, useLayoutEffect, useRef, useState, type CSSProperties, type ReactNode } from 'react'
import { ArrowLeft, ClipboardCheck, Ellipsis, MessagesSquare, RotateCcw, X } from 'lucide-react'
import { JaitClient } from '@jait/api-client'
import type { ResponseStyle, SessionInfo } from '@jait/shared'
import { Button } from '@/components/ui/button'
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from '@/components/ui/dropdown-menu'
import { LoadingState } from '@/components/ui/loading-state'
import { TooltipHint } from '@/components/ui/tooltip'
import { getApiUrl } from '@/lib/gateway-url'
import type { ParallelChatPrompt } from '../app-shell/parallel-chat-panel'
import { RunReviewPanel, type RunReviewProps } from './run-review'
import './run-workspace.css'

const ParallelChatPanel = lazy(async () => ({ default: (await import('../app-shell/parallel-chat-panel')).ParallelChatPanel }))
const emptyList: never[] = []
const noFiles = async () => emptyList

type Pane = { kind: 'review' | 'opening' | 'error' }
  | { kind: 'question'; session: SessionInfo; initialPrompt?: ParallelChatPrompt }

function savedQuestion(key: string) {
  try { return localStorage.getItem(key) } catch { return null }
}

export function useRunWorkspace(id: string | null, token: string | null, worker = false) {
  const sourceKey = `jait.question.${worker ? 'thread' : 'chat'}.${id}`
  const [pane, setPane] = useState<Pane>()
  const [saved, setSaved] = useState(() => savedQuestion(sourceKey))
  const trigger = useRef<HTMLButtonElement>(null)
  const menuSelected = useRef(false)
  const origin = useRef<HTMLElement | null>(null)
  const pending = useRef<symbol | null>(null)

  // A fork can finish after the user closes the pane or changes sources.
  useLayoutEffect(() => {
    setPane(undefined)
    setSaved(savedQuestion(sourceKey))
    return () => { pending.current = null }
  }, [sourceKey])

  const close = useCallback(() => {
    pending.current = null
    setPane(undefined)
    const target = origin.current
    requestAnimationFrame(() => {
      if (target?.isConnected && target.getClientRects().length) target.focus()
      else trigger.current?.focus()
    })
  }, [])

  function review(target: HTMLElement | null) {
    pending.current = null
    origin.current = target
    setPane({ kind: 'review' })
  }

  async function ask(existing: string | null, draft?: { text: string; editor: HTMLElement; accepted: () => void }) {
    if (!id || pending.current) return
    const request = Symbol()
    pending.current = request
    origin.current = draft?.editor ?? trigger.current
    setPane({ kind: 'opening' })
    try {
      const client = new JaitClient({ baseUrl: getApiUrl(), wsUrl: '', token: token ?? undefined })
      const branch = existing ? await client.questionSession(existing) : await client.createSideQuestion(id, worker)
      if (pending.current !== request) return
      const source = JSON.parse(branch.metadata ?? '{}').branch
      if (!branch.id || branch.id === id || (existing && branch.id !== existing)
        || source?.kind !== 'question' || source.toolFree !== true
        || (worker ? source.threadId : source.parentSessionId) !== id) throw Error()
      const initialPrompt = draft?.text ? { content: draft.text, onSubmitted: draft.accepted } : undefined
      setPane({ kind: 'question', session: branch, initialPrompt })
      if (draft && !initialPrompt) draft.accepted()
      setSaved(branch.id)
      try { localStorage.setItem(sourceKey, branch.id) } catch { /* History still holds the session. */ }
    } catch {
      if (pending.current === request) setPane({ kind: 'error' })
    } finally {
      if (pending.current === request) pending.current = null
    }
  }

  function select(action: () => void) {
    return () => {
      menuSelected.current = true
      action()
    }
  }

  const label = worker ? 'Thread actions' : 'Chat actions'
  const menu = id && (
    <DropdownMenu modal={false} onOpenChange={open => { if (open) menuSelected.current = false }}>
      <DropdownMenuTrigger asChild>
        <TooltipHint content={label}>
          <Button
            ref={trigger}
            type="button"
            variant={pane ? 'selected' : 'ghost'}
            size="icon"
            aria-label={label}
            className="aria-expanded:bg-primary/15 aria-expanded:text-foreground"
          >
            <Ellipsis aria-hidden="true" />
          </Button>
        </TooltipHint>
      </DropdownMenuTrigger>
      {/* Unmount the menu immediately so its dismiss layer cannot consume Escape in the pane. */}
      <DropdownMenuContent side="top" align="end"
        className="w-56 max-w-[calc(100vw-1rem)] min-w-0 data-[state=closed]:!animate-none"
        onCloseAutoFocus={event => { if (menuSelected.current) event.preventDefault() }}>
        <DropdownMenuItem onSelect={select(() => review(trigger.current))} className="gap-2">
          <ClipboardCheck aria-hidden="true" className="size-icon-md" />Review run
        </DropdownMenuItem>
        <DropdownMenuItem onSelect={select(() => void ask(null))} className="gap-2">
          <MessagesSquare aria-hidden="true" className="size-icon-md" />
          <span>Ask a side question<span className="block text-xs text-muted-foreground">Jait · No tools</span></span>
        </DropdownMenuItem>
        {saved && <DropdownMenuItem onSelect={select(() => void ask(saved))} className="gap-2">
          <RotateCcw aria-hidden="true" className="size-icon-md" />Resume question
        </DropdownMenuItem>}
      </DropdownMenuContent>
    </DropdownMenu>
  )

  const recovery = id && <Button type="button" variant="outline" size="sm" onClick={event => review(event.currentTarget)}>
    Review progress
  </Button>
  const onSideQuestion = id ? (text: string, accepted: () => void, editor: HTMLElement) => {
    void ask(null, { text, editor, accepted })
  } : undefined
  return { pane, id, token, worker, sourceKey, close, menu, recovery, onSideQuestion }
}

type WorkspaceProps = Pick<RunReviewProps, 'messages' | 'todos' | 'status'> & {
  run: ReturnType<typeof useRunWorkspace>
  children: ReactNode
  mobile: boolean
  responseStyle: ResponseStyle
  style?: CSSProperties
}

export function RunWorkspace({ run, children, mobile, responseStyle, style, ...review }: WorkspaceProps) {
  const { id, pane, token, worker, sourceKey, close } = run
  const heading = useRef<HTMLHeadingElement>(null)
  useLayoutEffect(() => {
    if (pane) heading.current?.focus({ preventScroll: true })
  }, [pane])

  const title = pane?.kind === 'review' ? 'Run review' : 'Side question'
  return <div className="run-workspace flex min-h-0 min-w-0 flex-1 overflow-hidden" style={style}
    data-open={!!pane && !!id}>
    {children}
    {pane && id && (
      <aside aria-label={title} className="run-pane flex min-h-0 min-w-0 flex-col bg-background"
        onKeyDown={event => {
          if (event.key !== 'Escape' || event.defaultPrevented) return
          event.stopPropagation()
          close()
        }}>
        <header className="flex shrink-0 items-center gap-2 border-b px-2 py-1">
          <Button type="button" variant="ghost" size="panel-icon" className="run-back" onClick={close}
            aria-label={worker ? 'Back to thread' : 'Back to chat'}><ArrowLeft aria-hidden="true" className="rtl:rotate-180" /></Button>
          <div className="min-w-0 flex-1 px-1 [overflow-wrap:anywhere]">
            <h2 tabIndex={-1} ref={heading} className="ui-workspace-heading focus:outline-none">{title}</h2>
            {pane.kind === 'question' && <p className="text-xs text-muted-foreground">Frozen snapshot · Jait · No tools</p>}
          </div>
          <Button type="button" variant="ghost" size="panel-icon" className="run-close" onClick={close}
            aria-label={pane.kind === 'review' ? 'Close run review' : 'Close side question'}><X aria-hidden="true" /></Button>
        </header>
        {pane.kind === 'review' && <RunReviewPanel {...review} sourceKey={sourceKey} id={id} worker={worker} token={token} />}
        {pane.kind === 'opening' && <LoadingState label="Opening question…" />}
        {pane.kind === 'error' && <LoadingState label="Side question" error="Could not open this question. Check that the source is available and the gateway supports side questions, then try again." />}
        {pane.kind === 'question' && <div className="relative flex min-h-0 flex-1">
          <Suspense fallback={<LoadingState label="Opening question…" />}>
            <ParallelChatPanel key={pane.session.id} isolated initialPrompt={pane.initialPrompt} token={token}
              session={pane.session} provider="jait" model={null} responseStyle={responseStyle} reasoningEffort={null}
              availableFiles={emptyList} availableSkills={emptyList} onSearchFiles={noFiles} isMobile={mobile}
              showDivider={false} showHideButton={false} onClose={close} />
          </Suspense>
        </div>}
      </aside>
    )}
  </div>
}
