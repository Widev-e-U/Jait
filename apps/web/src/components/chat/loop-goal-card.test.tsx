import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import type { ChatLoop } from '@jait/shared'
import { describe, expect, it } from 'vitest'
import { LoopGoalCard } from './loop-goal-card'
import { TeamGoalCard, teamGoalAsLoop } from '@/components/manager/team-room'

const loop: ChatLoop = {
  id: 'goal', goal: 'Finish migration', criteria: ['All checks pass'], status: 'error',
  iteration: 6, revision: 13, checkedIteration: 4, summary: 'Workspace is out of credits',
  nextMessage: '', evidence: [], updatedAt: '2026-10-24T10:33:19.836Z',
}

const render = (mobile: boolean, goal = loop) => renderToStaticMarkup(createElement(LoopGoalCard, {
  loop: goal, sessionId: 'goal-chat', mobile, onControl: async () => {},
}))

describe('stopped goal visibility', () => {
  it('shows the error while the mobile goal is collapsed', () => {
    const html = render(true)
    expect(html).toContain('aria-expanded="false"')
    expect(html).toContain('role="status"')
    expect(html).toContain('Stopped · error')
    expect(html).toContain('Workspace is out of credits')
    expect(html).toContain('text-destructive')
  })
  it('shows the error and recovery action in the expanded goal', () => {
    const html = render(false)
    expect(html).toContain('role="alert"')
    expect(html).toContain('Workspace is out of credits')
    expect(html).toContain('Resolve the error, then resume the goal')
    expect(html).toContain('Resume goal loop')
  })
  it.each(['paused', 'waiting', 'completed'] as const)('keeps %s visible on mobile', status => {
    const html = render(true, { ...loop, status })
    expect(html).toContain(status)
    expect(html).not.toContain('Stopped · error')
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
  it('lays team milestones out vertically with a centered arrow below each step', () => {
    const html = renderToStaticMarkup(createElement(TeamGoalCard, { roomId: 'room', goal: teamGoal, mobile: true }))
    expect(html).not.toContain('line-clamp-3')
    expect(html).not.toContain('overflow-x-auto')
    expect(html).toContain('overflow-y-auto')
    expect(html).toContain('flex-col')
    expect(html).toContain('flex justify-center py-0.5')
    expect(html.match(/lucide-arrow-down/g)).toHaveLength(teamGoal.criteria.length - 1)
    const firstStep = html.indexOf('Issue closed')
    const arrowBelowFirst = html.indexOf('lucide-arrow-down')
    const secondStep = html.indexOf('Board updated')
    expect(firstStep).toBeGreaterThan(-1)
    expect(arrowBelowFirst).toBeGreaterThan(firstStep)
    expect(secondStep).toBeGreaterThan(arrowBelowFirst)
    // Mobile keeps the compact collapsed peek; desktop gets more height.
    expect(html).toContain('max-h-44')
  })
  it('gives desktop milestones a taller capped viewport', () => {
    expect(renderTeam(teamGoal)).toContain('max-h-[min(22rem,45vh)]')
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

describe('goal progress diagnostics', () => {
  it('shows repeated checkpoint warnings and measured timings', () => {
    const html = render(false, { ...loop, status: 'running', stalledChecks: 2, lastTurnDurationMs: 12500, monitor: { status: 'accepted', reviewedRevision: 12, reviewedAt: loop.updatedAt, durationMs: 750, criteriaPassed: [], progress: 'stalled', reason: '' } })
    expect(html).toContain('2 consecutive checkpoints were flagged')
    expect(html).toContain('Last turn: 12.5s')
    expect(html).toContain('latest checkpoint review: 0.8s')
  })
  it('does not warn on a single flagged checkpoint', () => {
    expect(render(false, { ...loop, status: 'running', stalledChecks: 1 })).not.toContain('consecutive checkpoints')
  })
})
