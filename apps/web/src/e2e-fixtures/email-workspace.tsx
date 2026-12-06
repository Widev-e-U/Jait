import { RecordedChangeDialog } from '@/components/chat/recorded-change-dialog'
import { useEffect, useState } from 'react'
import { jaitDestinationHref, jaitDestinationLink } from '@jait/shared'
import { subscribeNotificationNavigation } from '@/lib/notification-navigation'
import { EmailSettings } from '@/components/settings/EmailSettings'
import { createRoot } from 'react-dom/client'
import { Toaster } from 'sonner'
import { AuthProvider } from '@/hooks/useAuth'
import { ConfirmDialogProvider } from '@/components/ui/confirm-dialog'
import { TooltipProvider } from '@/components/ui/tooltip'
import { EmailPage } from '@/components/email/EmailPage'
import { ToolCallCard, type ToolCallInfo } from '@/components/chat/tool-call-card'
import '@/index.css'

const params = new URLSearchParams(window.location.search)
const chat = params.get('preview') === 'chat'
const settingsPreview = params.get('preview') === 'settings'
const changePreview = params.get('preview') === 'change'
const fixtureMessage = (window as unknown as { emailFixture?: Record<string, unknown> }).emailFixture || { id: 'm1', from: 'sender@example.test', subject: 'Welcome', bodyHtml: '<p>Hello</p>' }
const call: ToolCallInfo = {
  callId: 'mail-preview', tool: 'mcp__jait__email_view', args: { action: 'open', accountId: 'personal', messageId: 'm1' },
  status: 'success', startedAt: 1, completedAt: 2, result: { ok: true, message: 'Email preview', data: { accountId: 'personal', message: fixtureMessage } },
}
const changeCall: ToolCallInfo = {
  callId: 'signature-update', tool: 'settings.update', args: {}, status: 'success', startedAt: 1, completedAt: 2,
  result: { ok: true, message: 'Saved email settings', data: { id: 'work', destinationLinks: [
    jaitDestinationLink('email.signature', { accountId: 'work' }, 'View updated signature'),
    jaitDestinationLink('chat.change', { sessionId: 'fixture-chat', changeId: 'fixture-change' }, 'View recorded change'),
  ] } },
}
window.history.replaceState(null, '', settingsPreview
  ? jaitDestinationHref('email.signature', { accountId: params.get('accountId') ?? 'work' })
  : '/emails' + window.location.search)
document.documentElement.classList.add('dark')

function EmailFixture() {
  const [settings, setSettings] = useState(settingsPreview)
  useEffect(() => subscribeNotificationNavigation(async ({ link }) => {
    window.history.pushState(null, '', link)
    setSettings(new URL(link, window.location.origin).pathname === '/settings')
    window.dispatchEvent(new PopStateEvent('popstate'))
    return true
  }), [])
  if (settings) return <main className="mx-auto max-w-3xl space-y-6 p-4 sm:p-8">
    <h1 className="text-2xl font-semibold">Mail &amp; Calendar settings</h1>
    <EmailSettings token="fixture-token" />
  </main>
  if (chat || changePreview) return <div className="mx-auto max-w-3xl p-4"><ToolCallCard call={chat ? call : changeCall} /><RecordedChangeDialog activeSessionId="fixture-chat" /></div>
  return <EmailPage isMobile={window.innerWidth < 768} />
}

createRoot(document.getElementById('root')!).render(
  <AuthProvider><ConfirmDialogProvider><TooltipProvider>
    <div className="h-dvh overflow-auto bg-background text-foreground"><EmailFixture /></div><Toaster />
  </TooltipProvider></ConfirmDialogProvider></AuthProvider>,
)
