import { useCallback, useEffect, useState } from 'react'
import { SquareTerminal, X } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { TerminalView } from './lazy-terminal-view'
import { useConfiguredTheme } from '@/hooks/use-configured-theme'

export interface DetachedTerminalPayload {
  id: string
  terminalId: string
  token: string | null
  label: string
  theme: 'light' | 'dark'
  projectRoot: string | null
}

const STORAGE_PREFIX = 'jait:detached-terminal:'

function getStorageKey(id: string): string {
  return `${STORAGE_PREFIX}${id}`
}

export function saveDetachedTerminal(payload: DetachedTerminalPayload): void {
  localStorage.setItem(getStorageKey(payload.id), JSON.stringify(payload))
}

export function loadDetachedTerminal(id: string): DetachedTerminalPayload | null {
  const raw = localStorage.getItem(getStorageKey(id))
  if (!raw) return null
  try {
    return JSON.parse(raw) as DetachedTerminalPayload
  } catch {
    return null
  }
}

export function clearDetachedTerminal(id: string): void {
  localStorage.removeItem(getStorageKey(id))
}

export function DetachedTerminalView({ detachedId }: { detachedId: string }) {
  const [payload, setPayload] = useState<DetachedTerminalPayload | null>(() => loadDetachedTerminal(detachedId))
  useConfiguredTheme(payload?.theme ?? 'dark')

  useEffect(() => {
    const sync = () => setPayload(loadDetachedTerminal(detachedId))
    sync()
    window.addEventListener('storage', sync)
    return () => window.removeEventListener('storage', sync)
  }, [detachedId])

  useEffect(() => {
    if (!payload) return
    document.title = payload.label || 'Terminal'
  }, [payload])

  const handleClose = useCallback(() => {
    clearDetachedTerminal(detachedId)
    window.close()
  }, [detachedId])

  if (!payload) {
    return (
      <div className="flex h-screen items-center justify-center bg-background text-muted-foreground">
        Terminal session not found.
      </div>
    )
  }

  return (
    <div className="flex h-dvh flex-col bg-background text-foreground">
      <div className="ui-panel-toolbar justify-between">
        <div className="flex min-w-0 items-center gap-2 ps-2">
          <SquareTerminal className="size-icon-md shrink-0 text-muted-foreground" aria-hidden="true" />
          <span className="ui-workspace-heading truncate">{payload.label}</span>
        </div>
        <Button type="button" variant="ghost" size="panel-icon" onClick={handleClose}
          className="shrink-0 text-muted-foreground" aria-label="Close terminal window">
          <X aria-hidden="true" />
        </Button>
      </div>
      <TerminalView
        terminalId={payload.terminalId}
        className="min-h-0 flex-1 px-2.5 py-2"
        token={payload.token}
        projectRoot={payload.projectRoot}
      />
    </div>
  )
}
