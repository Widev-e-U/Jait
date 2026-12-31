import { ConfirmDialogProvider } from '@/components/ui/confirm-dialog'
import { createRoot } from 'react-dom/client'
import { useUiGuide } from '@/components/app-shell/ui-guide'
import { GuidedPage } from '@/components/app-shell/guide-targets'
import { lazy, Suspense } from 'react'
import { CalendarPage } from '@/components/calendar/CalendarPage'
import { TooltipProvider } from '@/components/ui/tooltip'
import { Conversation } from '@/components/chat/conversation'
import '@/index.css'

const Settings = lazy(() => import('@/components/settings/SettingsPage').then(m => ({ default: m.SettingsPage })))
const noop = async () => {}

const historyText = Array.from({ length: 1000 }, (_, i) => `Earlier message ${i + 1}. ` + 'Here is a sample from the conversation. '.repeat(8))
const rows = historyText.map((text, i) => <div key={i}>{text}</div>)
// Reading an unmounted row measures full-history estimate passes.
Object.defineProperty(historyText, 500, {
  get() {
    performance.mark('guide-history-read')
    return rows[500].props.children
  },
})

function Preview() {
  const guide = useUiGuide('fixture')
  return <TooltipProvider><ConfirmDialogProvider>
    {guide.floating && <GuidedPage.Provider value><div {...guide.surfaceProps}>
      <div className="w-full overflow-auto">{guide.page === 'calendar' && <CalendarPage />}
        {guide.page === 'settings' && <Suspense fallback="Loading settings…">
          <Settings focusNodeId={null} username="Sample" token={null} apiKeys={{}} onSaveApiKeys={noop}
            sttProvider="whisper" onSttProviderChange={noop} defaultChatRuntimeMode="supervised"
            onDefaultChatRuntimeModeChange={noop} chatStreamingAction="steer" onChatStreamingActionChange={noop}
            jaitBackend="openai" onJaitBackendChange={noop} onClearArchive={async () => 0}
            onClearArchivedProjects={async () => 0} onFetchArchivedProjects={async () => []}
            onRestoreProject={async () => false} updateInfo={null} updateChecking={false} onCheckUpdate={noop}
            onApplyUpdate={noop} updateApplying={false} releases={null} releasesLoading={false}
            onCheckChangelog={noop} platform="web" />
        </Suspense>}</div>
    </div></GuidedPage.Provider>}
    <div {...guide.panelProps}>
      {guide.toolbar}
      <section className="flex h-dvh flex-col gap-5 p-5 text-sm">
        <Conversation className="min-h-0 flex-1" messageContents={historyText}>{rows}</Conversation>
        <p className="self-end rounded-2xl bg-muted px-4 py-3">How do I see next month?</p>
        <div className="flex items-center gap-2 font-semibold">
          <span className="grid size-7 place-items-center rounded-lg bg-teal-700 text-white">J</span> Jait
        </div>
        <p>Use the highlighted arrow beside the month. I can show you the next month here and keep this conversation open.</p>
        <label className="mt-auto rounded-2xl border p-3">
          <textarea aria-label="Message" placeholder="Ask Jait…" className="w-full resize-none bg-transparent" />
          <span className="text-xs text-muted-foreground">Sample conversation</span>
        </label>
      </section>
    </div>
  </ConfirmDialogProvider></TooltipProvider>
}

createRoot(document.getElementById('root')!).render(<Preview />)
