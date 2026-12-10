import { useRef, useState } from 'react'
import { createRoot } from 'react-dom/client'
import { ConfirmDialogProvider } from '@/components/ui/confirm-dialog'
import { Message } from '@/components/chat/message'
import { OpenUIActionContext } from '@/components/chat/openui-block'
import { PromptInput, type PromptInputHandle } from '@/components/chat/prompt-input'
import { TooltipProvider } from '@/components/ui/tooltip'
import { AssistantMarkdown } from '@/components/chat/assistant-markdown'
import type { LlmContextFlow } from '@/hooks/useChat'
import '../index.css'

const partial = [
  'Before',
  '',
  '```openui',
  'root = Panel("Status", [badges, stats, prog, charts, tabs, tasks, more, actions])',
  'badges = Row([b1, b2])',
  'b1 = Badge("Healthy", "success")',
  'b2 = Badge("OpenUI v2", "info")',
  'stats = Grid(3, [metric, m2, m3])',
  'metric = Metric("Done", "3", "of 5")',
  'm2 = Metric("Latency", "42ms", "p95 gateway")',
  'm3 = Metric("Tests", "100%", "all passing")',
  'prog = Progress("Migration Progress", 78, 100, "78% complete")',
  'charts = Grid(2, [bar, line])',
  'bar = BarChart("Latency by Service", ["Gateway", "Web UI", "SQLite", "MCP"], [42, 18, 9, 27], "ms")',
  'line = LineChart("Requests / min", ["10:00", "10:05 UTC after the first rollout", "10:10", "10:15", "10:20"], [120, 165, 148, 210, 195])',
  'tabs = Tabs([tab1, tab2])',
  'tab1 = Tab("Overview", [notice, tbl, notes])',
  'notes = Form("deployForm", "Release Notes", [note])',
  'note = Input("note", "Build note")',
  'notice = Callout("info", "Interactive replies enabled", "Buttons and forms send visible chat replies without running tools silently.")',
  'tbl = Table(["Component", "Category", "Status"], [["BarChart / LineChart", "Charts", "Ready"], ["Table / KeyValue", "Data", "Ready"], ["Form / ActionButton", "Interactive", "Ready"]], "OpenUI Catalog")',
  'tab2 = Tab("Configure", [kv, form])',
  'kv = KeyValue([kv1, kv2])',
  'kv1 = KV("Host", "movable-base")',
  'kv2 = KV("Mode", "Native Tailwind")',
  'form = Form("deployForm", "Quick Release Form", [f1, f2, f3], "Send choices")',
  'f1 = Input("target", "Target branch", "main", "main")',
  'f2 = Select("bump", "Version bump", ["patch", "minor", "major"], "patch")',
  'f3 = Toggle("runE2e", "Run E2E suite", true)',
  'tasks = Checklist("Next", ["Review", "Test"])',
].join('\n')

const complete = [
  partial,
  'more = Details("Notes", "Ready to review")',
  'actions = Row([act1, act2])',
  'act1 = ActionButton("Run healthcheck", "Run bun run healthcheck", "default")',
  'act2 = ActionButton("Inspect diff", "Inspect diff", "outline")',
  '```',
  '',
  'After',
  '',
  'A self-contained dashboard can still ask for a card:',
  '',
  '```openui',
  'root = Panel("Deploy summary", [deployStats, deployNote], "card")',
  'deployStats = Grid(2, [build, coverage])',
  'build = Metric("Build", "Passed", "4m 12s")',
  'coverage = Metric("Coverage", "87%", "+2.1% since last run")',
  'deployNote = Callout("success", "Ready to ship", "All checks are green.")',
  '```',
].join('\n')

function useFixtureComposer(onSendReply: (reply: string) => void) {
  const ref = useRef<PromptInputHandle>(null)
  const [draft, setDraft] = useState('')
  const onDraftReply = (message: string) => {
    const composer = ref.current
    if (!composer) return
    composer.insertSegments([{ type: 'text', text: composer.getSegments().length ? `\n\n${message}` : message }])
    composer.focus()
  }
  const composer = (
    <PromptInput
      ref={ref}
      value={draft}
      onChange={setDraft}
      onSubmit={() => {
        onSendReply(draft.trim())
        setDraft('')
      }}
    />
  )
  return { onDraftReply, composer }
}

function Fixture() {
  const [finished, setFinished] = useState(false)
  const [replies, setReplies] = useState<string[]>([])
  const onSendReply = (reply: string) => setReplies((prev) => [...prev, reply])
  const { onDraftReply, composer } = useFixtureComposer(onSendReply)

  return (
    <TooltipProvider>
      <main className="mx-auto max-w-3xl space-y-4 p-6">
        <div className="flex items-center gap-3">
          <button
            type="button"
            className="rounded-md border border-border bg-background px-3 py-1.5 text-xs font-medium hover:bg-muted"
            onClick={() => setFinished(true)}
          >
            Finish stream
          </button>
          <span className="text-xs text-muted-foreground">
            {finished ? 'Stream complete' : 'Streaming…'}
          </span>
        </div>
        <OpenUIActionContext.Provider value={{ onSendReply, onDraftReply }}>
          <AssistantMarkdown content={finished ? complete : partial} isStreaming={!finished} />
        </OpenUIActionContext.Provider>
        {replies.length > 0 && (
          <section aria-label="Sent replies" className="space-y-2 rounded-lg border border-border bg-muted/30 p-3">
            <h2 className="text-xs font-semibold uppercase tracking-wide text-muted-foreground">Sent replies</h2>
            {replies.map((reply, idx) => (
              <pre key={idx} className="whitespace-pre-wrap rounded border border-border bg-background p-2 text-xs">
                {reply}
              </pre>
            ))}
          </section>
        )}
        {composer}
      </main>
    </TooltipProvider>
  )
}

const sampleResponse = [
  'Die Partnerliste ist abgeglichen, zwei Dateien haben sich geändert:',
  '',
  '```openui',
  'root = Panel("Projektstatus", [sync, files, notice, actions])',
  'sync = Metric("Nextcloud-Sync", "Aktiv", "Partnerliste abgeglichen")',
  'files = Table(["Datei", "Inhalt"], [["planung/Standortkonzept-Neufeld.html", "Lageplan"], ["index.html", "Partnerliste"]])',
  'notice = Callout("info", "Änderungen vorbereitet", "Neue Partner sind bereit zur Veröffentlichung.")',
  'actions = Row([update, review])',
  'update = ActionButton("Partnerliste aktualisieren und mit Nextcloud synchronisieren", "Aktualisiere die Partnerliste", "default")',
  'review = ActionButton("E-Mail-Entwurf prüfen", "Zeige den E-Mail-Entwurf", "outline")',
  '```',
].join('\n')

const sampleContext: LlmContextFlow = {
  provider: 'jait',
  rounds: [],
  memory: {
    query: 'Projektstatus',
    retrieved: [{
      id: 'sample-memory',
      scope: 'project',
      content: 'Die Partnerliste wird mit Nextcloud synchronisiert.',
      updatedAt: '2026-12-03T00:00:00Z',
      source: 'Projekt-Notiz',
    }],
    injectedIds: ['sample-memory'],
    ignoredIds: [],
    savedIds: [],
  },
}

function MobileMessageFixture({ segmented }: { segmented: boolean }) {
  const [reply, setReply] = useState('')
  const [openedPath, setOpenedPath] = useState('')
  const { onDraftReply, composer } = useFixtureComposer(setReply)
  return (
    <TooltipProvider>
      <ConfirmDialogProvider>
        <OpenUIActionContext.Provider value={{ onSendReply: setReply, onDraftReply }}>
          <main className="mx-auto w-full max-w-3xl px-3">
            <Message role="user" content="Wie steht es um die Partnerliste?" />
            <Message
              role="assistant"
              content={sampleResponse}
              segments={segmented ? [{ type: 'text', content: sampleResponse }] : undefined}
              contextFlow={sampleContext}
              onOpenPath={setOpenedPath}
            />
            {openedPath ? <output aria-label="Opened project file">{openedPath}</output> : null}
            <Message role="user" content={reply || 'Zeig mir bitte auch den E-Mail-Entwurf.'} />
            {composer}
          </main>
        </OpenUIActionContext.Provider>
      </ConfirmDialogProvider>
    </TooltipProvider>
  )
}

const layout = new URLSearchParams(location.search).get('layout')
if (layout) document.documentElement.classList.add('dark')
createRoot(document.getElementById('root')!).render(
  layout ? <MobileMessageFixture segmented={layout === 'segmented'} /> : <Fixture />,
)
