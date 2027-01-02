import { createRoot } from 'react-dom/client'
import { ConfirmDialogProvider } from '@/components/ui/confirm-dialog'
import { TooltipProvider } from '@/components/ui/tooltip'
import { NetworkPanel } from '@/components/network/network-panel'
import '@/index.css'

// Exercise the production graph and detail panel with deterministic HTTP inventory.
const host = document.createElement('div')
host.id = 'network-resource-fixture'
host.style.cssText = 'position:fixed;inset:0;background:hsl(var(--background))'
document.body.append(host)
createRoot(host).render(<TooltipProvider><ConfirmDialogProvider><NetworkPanel token="fixture" sessionId="fixture" /></ConfirmDialogProvider></TooltipProvider>)
