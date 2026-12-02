import type { OrchestrationRunView, OrchestrationTaskView } from '@jait/shared'
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'

import { PlanRunDetail, type PlanRunDetailProps } from './PlanRunPanel'

const noop = () => {}

/** Text of the rendered markup, with React's text-node comments and tags removed. */
function textOf(html: string): string {
  return html.replace(/<!--.*?-->/g, '').replace(/<[^>]+>/g, ' ').replace(/\s+/g, ' ')
}

function render(overrides: Partial<PlanRunDetailProps> & Pick<PlanRunDetailProps, 'run'>): string {
  return renderToStaticMarkup(
    <PlanRunDetail
      drafts={{}}
      attempts={{}}
      busy={false}
      onDraftChange={noop}
      onShowAttempts={noop}
      onCancel={noop}
      onResume={noop}
      onDecideApproval={noop}
      {...overrides}
    />,
  )
}

function task(overrides: Partial<OrchestrationTaskView> & Pick<OrchestrationTaskView, 'taskId' | 'state'>): OrchestrationTaskView {
  return {
    title: `Task ${overrides.taskId}`,
    dependsOn: [],
    resources: { reads: [], writes: [], protects: [] },
    attemptCount: 1,
    maxAttempts: 2,
    currentAttemptId: null,
    lastError: null,
    agentRef: null,
    worktreeRef: null,
    verification: null,
    result: null,
    startedAt: null,
    finishedAt: null,
    ...overrides,
  } as OrchestrationTaskView
}

function run(overrides: Partial<OrchestrationRunView>): OrchestrationRunView {
  return {
    id: 'run-1',
    planId: 'plan-1',
    title: 'Guide plan',
    status: 'running',
    paused: false,
    maxWorkers: 2,
    error: null,
    createdAt: '2026-11-18T10:00:00.000Z',
    updatedAt: '2026-11-18T10:05:00.000Z',
    finishedAt: null,
    workerSessionId: 'workflow:run-1',
    pendingApprovals: [],
    originSessionId: null,
    integrationBranch: null,
    tasks: [],
    ...overrides,
  }
}

describe('PlanRunDetail review branch and workers', () => {
  const integration = {
    runId: 'run-1', exists: true, branch: 'jait/wf/run-1/integration', head: 'abc', targetBranch: 'main', targetHead: 'def',
    applied: false, commitsAhead: 3, changedFiles: ['docs/a.md', 'src/b.ts'], changedFilesOmitted: 0, worktrees: 2,
  }

  it('offers apply and clean-up only once the run has finished, and names the target branch', () => {
    const running = textOf(render({ run: run({ status: 'running', integrationBranch: integration.branch }), integration, onApply: noop, onCleanup: noop }))
    expect(running).toContain('jait/wf/run-1/integration')
    expect(running).toContain('3 commit(s) not yet in main, changing 2 file(s)')
    expect(running).not.toContain('Apply to main')
    const passed = textOf(render({ run: run({ status: 'passed', integrationBranch: integration.branch }), integration, onApply: noop, onCleanup: noop }))
    expect(passed).toContain('Apply to main')
    expect(passed).toContain('Remove clean worktrees')
    const failed = textOf(render({ run: run({ status: 'failed', integrationBranch: integration.branch }), integration, onApply: noop, onCleanup: noop }))
    expect(failed).toContain('Apply partial result to main')
    const applied = textOf(render({ run: run({ status: 'passed' }), integration: { ...integration, applied: true }, onApply: noop, onCleanup: noop }))
    expect(applied).toContain('Applied to main.')
    expect(applied).not.toContain('Apply to main')
  })

  it('shows each task\'s worker and tools', () => {
    const html = textOf(render({
      run: run({
        tasks: [
          task({ taskId: 'research', state: 'ready', workerLabel: 'agent:Rita', tools: ['web.search', 'web.fetch'] }),
          task({ taskId: 'verify', state: 'pending', workerLabel: 'none', tools: [] }),
          task({ taskId: 'port', state: 'pending', workerLabel: 'acp:claude-code', tools: [] }),
        ],
      }),
    }))
    expect(html).toContain('agent:Rita')
    expect(html).toContain('Tools: web.search, web.fetch')
    expect(html).toContain('Check-only task')
    expect(html).toContain('Agent brings its own tools')
  })
})

describe('PlanRunDetail', () => {
  it('shows an interrupted task with a decision and note for the owner, and the ACP worker that held it', () => {
    const html = textOf(render({
      run: run({
        status: 'interrupted',
        tasks: [
          task({ taskId: 'A', title: 'Analyse', state: 'passed', result: { summary: 'Mapped the parser' } as OrchestrationTaskView['result'] }),
          task({
            taskId: 'B',
            title: 'Write guide',
            state: 'interrupted',
            dependsOn: ['A'],
            agentRef: 'acp:claude-code:attempt-1',
            worktreeRef: '/state/worktrees/workflow/run-1/B',
            lastError: 'The worker stopped before its turn finished',
          }),
        ],
      }),
    }))

    expect(html).toContain('1 of 2 tasks passed, up to 2 at once')
    expect(html).toContain('Mapped the parser')
    expect(html).toContain('ACP agent · claude-code')
    expect(html).toContain('After A')
    expect(html).toContain('The worker stopped before its turn finished')
    expect(html).toContain('Decide each interrupted task after you inspect its worktree')
    expect(html).toContain('Resume run')
    expect(html).toContain('Cancel run')
  })

  it('shows the approvals a worker waits on, with approve and refuse for the owner', () => {
    const html = textOf(render({
      run: run({
        pendingApprovals: [{ id: 'req-1', toolName: 'acp.claude-code', summary: 'claude-code asks to run "Edit file"', createdAt: '2026-11-18T10:04:00.000Z' }],
        tasks: [task({ taskId: 'B', state: 'running', agentRef: 'acp:claude-code:attempt-1' })],
      }),
    }))

    expect(html).toContain('Waiting for approval (1)')
    expect(html).toContain('acp.claude-code')
    expect(html).toContain('Edit file')
    expect(html).toContain('Approve')
    expect(html).toContain('Refuse')
    expect(html).toContain('in the chat that started the run when it was started from chat')
  })

  it('shows Git-observed scope evidence even if the worker omitted changed files', () => {
    const html = textOf(render({
      run: run({ status: 'passed', tasks: [task({ taskId: 'W', state: 'passed' })] }),
      attempts: { W: [{
        id: 'attempt-1', attemptNo: 1, state: 'passed', agentRef: null, worktreeRef: null,
        error: null, startedAt: '2026-11-18T10:00:00.000Z', finishedAt: '2026-11-18T10:01:00.000Z', result: null,
        verification: [{ gateId: 'system:scope', label: 'scope', required: true, passed: true, detail: '1 changed file(s) inside scope; changed: tests/example.test.ts' }],
      }] },
    }))

    expect(html).toContain('system:scope passed')
    expect(html).toContain('changed: tests/example.test.ts')
  })

  it('offers no resume or cancel for a finished run, and no decisions', () => {
    const html = textOf(render({
      run: run({ status: 'passed', finishedAt: '2026-11-18T10:09:00.000Z', tasks: [task({ taskId: 'A', state: 'passed' })] }),
    }))

    expect(html).toContain('Passed')
    expect(html).not.toContain('Resume run')
    expect(html).not.toContain('Cancel run')
    expect(html).not.toContain('Decide each interrupted task')
  })

  it('lets a paused running run be resumed without any interrupted task', () => {
    const html = textOf(render({ run: run({ paused: true, tasks: [task({ taskId: 'A', state: 'running' })] }) }))

    expect(html).toContain('Paused')
    expect(html).toContain('Resume run')
    expect(html).not.toContain('Decide each interrupted task')
  })
})
