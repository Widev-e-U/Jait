import { AuthProvider } from '@/hooks/useAuth'
import { createRoot } from 'react-dom/client'
import { JobsPage } from '@/components/jobs/JobsPage'
import { ConfirmDialogProvider } from '@/components/ui/confirm-dialog'
import { TooltipProvider } from '@/components/ui/tooltip'
import '@/index.css'

window.history.replaceState(null, '', `/jobs${window.location.search}`)

createRoot(document.getElementById('root')!).render(
  <AuthProvider><ConfirmDialogProvider><TooltipProvider><div className="min-h-dvh bg-background text-foreground"><JobsPage /></div></TooltipProvider></ConfirmDialogProvider></AuthProvider>,
)
