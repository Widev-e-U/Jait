import { lazy, Suspense } from 'react'
import { Button } from '@/components/ui/button'
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from '@/components/ui/dialog'
import { agentsApi, type ProviderId } from '@/lib/agents-api'

const ProviderLoginTerminalView = lazy(() => import('./provider-login-terminal-view'))

export interface ProviderLoginDialogState {
  providerId: ProviderId
  terminalId: string
  label: string
}

export function ProviderLoginDialog({ login, onClose, onComplete }: {
  login: ProviderLoginDialogState | null
  onClose: () => void
  onComplete: () => void
}) {
  if (!login) return null

  const close = () => {
    void agentsApi.closeProviderLoginTerminal(login.providerId, login.terminalId).catch(() => {})
    onClose()
  }

  return (
    <Dialog open onOpenChange={open => { if (!open) close() }}>
      <DialogContent className="w-[calc(100vw-1.5rem)] max-w-2xl">
        <DialogHeader>
          <DialogTitle>{login.label} login</DialogTitle>
          <DialogDescription>Choose an integration and follow OpenCode’s prompts to sign in.</DialogDescription>
        </DialogHeader>
        <Suspense fallback={<p role="status" className="text-sm text-muted-foreground">Opening OpenCode login…</p>}>
          <ProviderLoginTerminalView key={login.terminalId} {...login} onComplete={onComplete} />
        </Suspense>
        <DialogFooter>
          <Button variant="outline" onClick={close}>Close</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
