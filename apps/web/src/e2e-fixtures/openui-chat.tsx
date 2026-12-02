import { useState } from 'react'
import { createRoot } from 'react-dom/client'
import { TooltipProvider } from '@/components/ui/tooltip'
import { AssistantMarkdown } from '@/components/chat/assistant-markdown'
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
  'line = LineChart("Requests / min", ["10:00", "10:05", "10:10", "10:15", "10:20"], [120, 165, 148, 210, 195])',
  'tabs = Tabs([tab1, tab2])',
  'tab1 = Tab("Overview", [notice, tbl])',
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
  'act2 = ActionButton("Inspect diff", "Show git diff summary", "outline")',
  '```',
  '',
  'After',
].join('\n')

function Fixture() {
  const [finished, setFinished] = useState(false)
  const [replies, setReplies] = useState<string[]>([])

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
        <AssistantMarkdown
          content={finished ? complete : partial}
          isStreaming={!finished}
          onOpenUIAction={(msg) => setReplies((prev) => [...prev, msg])}
        />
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
      </main>
    </TooltipProvider>
  )
}

createRoot(document.getElementById('root')!).render(<Fixture />)
