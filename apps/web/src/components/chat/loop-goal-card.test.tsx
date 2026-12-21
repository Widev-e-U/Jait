import { loopProgress } from './loop-progress'
import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import type { ChatLoop } from '@jait/shared'
import { describe, expect, it } from 'vitest'
import { ChatLoopGoalPlacement, LoopGoalCard } from './loop-goal-card'
import { TeamGoalCard, teamGoalAsLoop } from '@/components/manager/team-room'

const loop: ChatLoop = {
  id: 'goal', goal: 'Finish migration', criteria: ['All checks pass'], status: 'error',
  iteration: 6, revision: 13, checkedIteration: 4, summary: 'Workspace is out of credits',
  nextMessage: '', evidence: [], updatedAt: '2026-10-24T10:33:19.836Z',
}

const render = (mobile: boolean, goal = loop) => renderToStaticMarkup(createElement(LoopGoalCard, {
  loop: goal, sessionId: 'goal-chat', mobile, onControl: async () => {},
}))

describe('compact chat progress', () => {
  const measurement = { workId: 'batch', unit: 'tests run', completed: 18, total: 32 }
  it('distinguishes automatic, stale and unavailable readings', () => {
    const snapshot = { sequence: 1, observedAt: loop.updatedAt }
    for (const mobile of [true, false]) {
      expect(render(mobile, { ...loop, measurement, progressSnapshot: { ...snapshot, status: 'current' } })).toContain('18/32 tests run · 56% · Auto')
      expect(render(mobile, { ...loop, measurement, progressSnapshot: { ...snapshot, status: 'stale' } })).toContain('18/32 tests run · 56% · Stale')
      expect(render(mobile, { ...loop, progressSnapshot: { ...snapshot, status: 'error' } })).toContain('Progress unavailable')
    }
  })
  it('uses the top strip for phones and vertical segments for desktop', () => {
    expect(render(true)).toContain('data-layout="phone"')
    expect(render(false)).toContain('data-layout="side"')
    expect(render(false)).toContain('Review milestones, 0/1 done')
    expect(render(false)).toContain('Finish conditions, 0 of 1 verified')
    expect(render(false)).not.toContain('data-live=')
    expect(render(true, { ...loop, status: 'running' })).toContain('data-live=')
  })

  it('preserves the exact fill and never rounds an unfinished batch to 100%', () => {
    const html = render(false, { ...loop, measurement, milestones: ['First', 'Batch', 'Last'], completedMilestones: 1 })
    expect(html).toContain('<span class="loop-fill"></span><span class="loop-track"><span class="loop-fill"')
    expect(html).toContain('<span class="loop-track"></span>')
    expect(html).not.toContain('data-live=')
    expect(html).toContain('18/32 tests run · 56%')
    expect(html).toContain('flex-basis:56.25%')
    expect(loopProgress({ ...loop, measurement: { ...measurement, total: 1000, completed: 999 } }).percent).toBe(99)
    expect(loopProgress({ ...loop, measurement: { ...measurement, completed: 0 } }).percent).toBe(0)
    expect(loopProgress({ ...loop, measurement: { ...measurement, milestone: 1 } }).reading).toBeUndefined()
    const full = loopProgress({ ...loop, status: 'running', measurement: { ...measurement, completed: 32 } })
    expect(full.percent).toBe(100)
    expect(full.verified).toBe(0)
    expect(full.finished).toBe(false)
  })

  it('separates mapped results, stale evidence, and hidden checks', () => {
    const checked: ChatLoop = { ...loop, evidence: ['hidden evidence'], checkResults: {
      revision: 12, at: '', attempt: 1, passed: true, turnsUsed: 1, guard: { passed: true, changed: [] },
      results: [{ criterion: 0, id: 'secret', passed: true, hidden: true, exitCode: 0, detail: 'private', durationMs: 1 }],
    } }
    expect(loopProgress(checked).verified).toBe(1)
    expect(loopProgress(checked).conditions[0].evidence).toBeUndefined()
    expect(loopProgress({ ...checked, revision: 14 }).verified).toBe(0)
  })

  it('keeps waiting, approval and accepted goals distinct', () => {
    const running = { ...loop, status: 'running' as const }
    expect(loopProgress(running, true).status).toBe('Needs approval')
    expect(loopProgress({ ...running, waitForExecution: { executionId: 'e', terminalId: 't' } }).active).toBe(false)
    expect(loopProgress({ ...running, completedMilestones: 1 }).status).toBe('Goal met')
  })

  it('shows unconfirmed progress without replacing the running status', () => {
    const running = { ...loop, status: 'running' as const, stalledChecks: 2 }
    expect(loopProgress(running)).toMatchObject({ status: 'Running', active: true, unconfirmedChecks: 2 })
    expect(render(false, running)).toContain('>Progress unconfirmed</span>')
    expect(render(true, running)).toContain('data-live=')
    expect(render(false, { ...running, stalledChecks: 1 })).not.toContain('Progress unconfirmed')
    expect(render(false, { ...running, status: 'paused' })).not.toContain('Progress unconfirmed')
  })
})

describe('team goals', () => {
  const teamGoal = { description: 'Ship #264', criteria: ['Issue closed', 'Board updated', 'Merged'], status: 'active' as const, evidence: ['closed in abc'] }
  const renderTeam = (goal: Parameters<typeof teamGoalAsLoop>[1]) => renderToStaticMarkup(createElement(TeamGoalCard, { roomId: 'room', goal, mobile: false }))

  it('treats criteria as milestones, completed up to the first criterion without evidence', () => {
    const loop = teamGoalAsLoop('room', teamGoal)
    expect(loop.criteria).toEqual(teamGoal.criteria)
    expect(loop.completedMilestones).toBe(1)
    expect(teamGoalAsLoop('room', { ...teamGoal, status: 'completed' }).completedMilestones).toBe(3)
  })
  it('uses live per-milestone states even when criteria complete out of order', () => {
    const goal: Parameters<typeof teamGoalAsLoop>[1] = {
      ...teamGoal,
      criteria: ['Issue closed', 'Board updated', 'Merged'],
      evidence: [],
      milestones: [
        { id: 'm0', criterion: 0, title: 'Issue closed', status: 'pending', evidence: [] },
        { id: 'm1', criterion: 1, title: 'Board updated', status: 'met', evidence: ['board link'] },
        { id: 'm2', criterion: 2, title: 'Merged', status: 'blocked', evidence: [], blockedReason: 'Waiting for maintainer' },
      ],
    }
    const loop = teamGoalAsLoop('room', goal)
    expect(loop.completedMilestones).toBe(1)
    const html = renderTeam(goal)
    expect(html).toContain('1/3')
    expect(html).toContain('(blocked)')
    expect(html).toContain('lucide-ban')
    expect(html).toContain('Waiting for maintainer')
    expect(html).toContain('active · 1 blocked')
  })
  it('lays desktop team milestones out vertically with a centered arrow below each step', () => {
    const html = renderTeam(teamGoal)
    expect(html).not.toContain('line-clamp-3')
    expect(html).not.toContain('overflow-x-auto')
    expect(html.match(/overflow-y-auto/g)).toHaveLength(1)
    expect(html).toContain('flex-col')
    expect(html).toContain('flex justify-center py-0.5')
    expect(html.match(/lucide-arrow-down/g)).toHaveLength(teamGoal.criteria.length - 1)
    const firstStep = html.indexOf('Issue closed')
    const arrowBelowFirst = html.indexOf('lucide-arrow-down')
    const secondStep = html.indexOf('Board updated')
    expect(firstStep).toBeGreaterThan(-1)
    expect(arrowBelowFirst).toBeGreaterThan(firstStep)
    expect(secondStep).toBeGreaterThan(arrowBelowFirst)
  })
  it('pins milestone numbers to the top-left so text wraps around them', () => {
    const html = renderTeam(teamGoal)
    // The badge floats at the start of the row, so the first lines of the
    // milestone text shorten beside it and later lines use the full width.
    expect(html).toContain('float-left me-2 mt-0.5 rtl:float-right')
    expect(html).not.toContain('flex min-h-8 items-center')
    expect(html).toContain('leading-none')
  })
  it('centers milestone numbers in the horizontal strip', () => {
    const html = renderToStaticMarkup(createElement(TeamGoalCard, { roomId: 'room', goal: teamGoal, mobile: true }))
    expect(html).toContain('self-center')
    expect(html).toContain('items-center justify-center')
    expect(html).not.toContain('float-left')
  })
  it('uses a single keyboard-scrollable card for vertical milestones', () => {
    const html = renderTeam(teamGoal)
    expect(html).toContain('data-testid="loop-goal-card" tabindex="0"')
    expect(html.match(/overflow-y-auto/g)).toHaveLength(1)
  })
  it('shows the team status and evidence without loop controls', () => {
    const html = renderTeam({ ...teamGoal, status: 'blocked' })
    expect(html).toContain('aria-label="Team goal"')
    expect(html).toContain('1/3')
    expect(html).toContain('blocked')
    expect(html).toContain('closed in abc')
    expect(html).not.toContain('goal loop')
    expect(html).not.toContain('turns')
  })
})

describe('goal placement in the desktop gutter', () => {
  const renderPlacement = (placement: Parameters<typeof ChatLoopGoalPlacement>[0]) =>
    renderToStaticMarkup(createElement(ChatLoopGoalPlacement, placement, createElement('div', null, 'Milestones')))

  it('uses the goal panel width while limiting only the milestones', () => {
    const html = renderPlacement({ mobile: false, panelWidth: 2000, top: 48 })
    expect(html).toContain('width:240px')
  })

  it('centers the whole stack vertically in the desktop gutter', () => {
    const html = renderPlacement({ mobile: false, panelWidth: 2000, top: 48 })
    expect(html).toContain('top:48px')
    expect(html).toContain('bottom:8px')
    expect(html).toContain('justify-center')
  })

  it('centers the goal panel horizontally in the space left of the transcript', () => {
    const html = renderPlacement({ mobile: false, panelWidth: 2000, top: 48 })
    expect(html).toContain('--chat-goal-gutter-left:156px')
    const narrow = renderPlacement({ mobile: false, panelWidth: 1440, top: 48 })
    expect(narrow).toContain('width:240px')
    expect(narrow).toContain('--chat-goal-gutter-left:16px')
  })

  it('moves to an in-flow rail when there is too little space beside the transcript', () => {
    const html = renderPlacement({ mobile: false, panelWidth: 1200, top: 8 })
    expect(html).toContain('relative mx-2 mb-2 shrink-0')
    expect(html).not.toContain('bottom:')
  })

  it('keeps the in-flow placement on mobile', () => {
    const html = renderPlacement({ mobile: true, panelWidth: 390, top: 56 })
    expect(html).toContain('relative mx-2 mb-2 shrink-0')
    expect(html).not.toContain('justify-center')
    expect(html).not.toContain('bottom:')
    expect(html).toContain('max-height:40%')
  })
})
