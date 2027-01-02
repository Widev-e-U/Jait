import { createRoot } from 'react-dom/client'
import type { OrchestrationRunView, OrchestrationTaskView, PlanTemplate } from '@jait/shared'
import { PlanRunDetail, PlanRunPanel } from '@/components/automation/PlanRunPanel'
import { PlanTemplateForm, PlanTemplatePicker } from '@/components/automation/PlanTemplatePicker'
import '../index.css'

const noop = () => {}

function task(overrides: Partial<OrchestrationTaskView> & Pick<OrchestrationTaskView, 'taskId' | 'title' | 'state'>): OrchestrationTaskView {
  return {
    dependsOn: [],
    resources: { reads: [], writes: [], protects: [] },
    workerLabel: 'jait',
    tools: [],
    attemptCount: 1,
    maxAttempts: 2,
    currentAttemptId: null,
    lastError: null,
    agentRef: '019f0000-aaaa-7000-8000-000000000001',
    worktreeRef: null,
    verification: null,
    result: null,
    startedAt: null,
    finishedAt: null,
    ...overrides,
  }
}

const planId = 'plan-1'
const run: OrchestrationRunView = {
  id: 'run-research',
  planId,
  title: 'Research exactly-once job queues',
  status: 'passed',
  paused: false,
  maxWorkers: 2,
  error: null,
  createdAt: '2026-12-02T08:00:00.000Z',
  updatedAt: '2026-12-02T08:20:00.000Z',
  finishedAt: '2026-12-02T08:20:00.000Z',
  workerSessionId: 'workflow:run-research',
  pendingApprovals: [],
  originSessionId: 'chat-1',
  integrationBranch: 'jait/wf/run-research/integration',
  tasks: [
    task({
      taskId: 'sources',
      title: 'Gather sources',
      state: 'passed',
      workerLabel: 'agent:Rita',
      tools: ['web.search', 'web.fetch', 'file.read', 'file.write'],
      resources: { reads: [], writes: ['docs/research/sources.json'], protects: [] },
      result: { taskId: 'sources', attemptId: 'a1', status: 'completed', summary: 'Collected five primary sources on delivery guarantees.', changedFiles: ['docs/research/sources.json'], artifacts: [], followUps: [] },
    }),
    task({
      taskId: 'draft',
      title: 'Draft the report',
      state: 'passed',
      dependsOn: ['sources'],
      workerLabel: 'jait:gemma4:e4b',
      tools: ['file.read', 'file.write', 'file.patch', 'web.fetch'],
      resources: { reads: ['docs/research/sources.json'], writes: ['docs/research/report.md'], protects: [] },
      result: { taskId: 'draft', attemptId: 'a2', status: 'completed', summary: 'Wrote the report with citations and a Sources section.', changedFiles: ['docs/research/report.md'], artifacts: [], followUps: [] },
    }),
    task({
      taskId: 'verify',
      title: 'Check the combined result',
      state: 'passed',
      dependsOn: ['draft'],
      workerLabel: 'none',
      agentRef: null,
      resources: { reads: ['.'], writes: [], protects: [] },
    }),
  ],
}

const integration = {
  runId: run.id,
  exists: true,
  branch: 'jait/wf/run-research/integration',
  head: '5d1c2e9',
  targetBranch: 'main',
  targetHead: 'a41b7f0',
  applied: false,
  commitsAhead: 4,
  changedFiles: ['docs/research/report.md', 'docs/research/sources.json'],
  changedFilesOmitted: 0,
  worktrees: 3,
}

const templates: PlanTemplate[] = [{
  id: 'research-report',
  title: 'Research a question and write a sourced report',
  description: 'Gather sources from the web, draft a report with citations, and pass it through structure, content and review gates. Needs no code.',
  parameters: [
    { name: 'question', description: 'The research question' },
    { name: 'report', description: 'Path of the report to write', default: 'docs/research/report.md' },
    { name: 'sources', description: 'Path of the source list to write', default: 'docs/research/sources.json' },
  ],
  tasks: [
    { id: 'sources', title: 'Gather sources', description: '', verification: [] },
    { id: 'draft', title: 'Draft the report', description: '', verification: [] },
  ],
}]

const root = createRoot(document.getElementById('root')!)
if (new URLSearchParams(location.search).has('pickers')) {
  // The browser tests intercept all API calls, including any resume request.
  root.render(<main className="mx-auto max-w-2xl">
    <PlanTemplatePicker repoId="repo-1" onCreated={noop} onCancel={noop} />
    <PlanRunPanel planId={planId} />
  </main>)
} else root.render(
  <main className="mx-auto max-w-2xl space-y-6 p-4">
    <section aria-label="Finished run" className="rounded-xl border p-3">
      <h1 className="mb-2 text-sm font-semibold">{run.title}</h1>
      <PlanRunDetail
        run={run}
        drafts={{}}
        attempts={{}}
        busy={false}
        onDraftChange={noop}
        onShowAttempts={noop}
        onCancel={noop}
        onResume={noop}
        onDecideApproval={noop}
        integration={integration}
        onApply={noop}
        onCleanup={noop}
      />
    </section>
    <section aria-label="Template picker" className="rounded-xl border">
      <PlanTemplateForm
        templates={templates}
        templateId="research-report"
        values={{ question: 'Which job queues support exactly-once delivery?' }}
        busy={false}
        onTemplateChange={noop}
        onValueChange={noop}
        onSubmit={noop}
        onCancel={noop}
      />
    </section>
  </main>,
)
