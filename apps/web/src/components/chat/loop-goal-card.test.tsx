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
  it('pins milestone numbers to the top-left so text wraps around them', () => {
    const html = renderTeam(teamGoal)
    // The badge floats at the start of the row, so the first lines of the
    // milestone text shorten beside it and later lines use the full width.
    expect(html).toContain('float-left me-2 mt-0.5 rtl:float-right')
    expect(html).not.toContain('flex min-h-8 items-center')
    expect(html).toContain('leading-none')
  })
  it('centers milestone numbers in the horizontal strip', () => {
    const html = render(true)
    expect(html).toContain('self-center')
    expect(html).toContain('items-center justify-center')
    expect(html).not.toContain('float-left')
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

describe('goal placement in the desktop gutter', () => {
  const renderPlacement = (placement: Parameters<typeof ChatLoopGoalPlacement>[0]) =>
    renderToStaticMarkup(createElement(ChatLoopGoalPlacement, placement, createElement('div', null, 'Milestones')))

  it('uses the goal panel width while limiting only the milestones', () => {
    const html = renderPlacement({ mobile: false, panelWidth: 2000, top: 48, headerHeight: 40, composerHeight: 120 })
    expect(html).toContain('width:240px')
    expect(html).toContain('[--chat-milestones-max-width:8rem]')
  })

  it('centers the whole stack vertically between header offset and composer', () => {
    const html = renderPlacement({ mobile: false, panelWidth: 2000, top: 48, headerHeight: 40, composerHeight: 120 })
    // Stretched from the top offset to just above the composer, with the
    // flex column centering its content on the vertical (main) axis.
    expect(html).toContain('top:48px')
    expect(html).toContain('bottom:128px')
    expect(html).toContain('justify-center')
    expect(html).not.toContain('left-2')
  })

  it('centers the goal panel horizontally in the space left of the transcript', () => {
    const html = renderPlacement({ mobile: false, panelWidth: 2000, top: 48, headerHeight: 40, composerHeight: 120 })
    expect(html).toContain('left:156px')
    const narrow = renderPlacement({ mobile: false, panelWidth: 1440, top: 48, headerHeight: 40, composerHeight: 120 })
    expect(narrow).toContain('width:240px')
    expect(narrow).toContain('left:16px')
  })

  it('shrinks to the gutter when the gutter is narrower than the cap', () => {
    // 1200px panel: transcript column starts at 152px, so the gutter is 136px
    // and the card fills it exactly, starting at the 8px panel inset.
    const html = renderPlacement({ mobile: false, panelWidth: 1200, top: 8, headerHeight: 0, composerHeight: 100 })
    expect(html).toContain('width:136px')
    expect(html).toContain('left:8px')
    expect(html).toContain('bottom:108px')
  })

  it('keeps each vertical milestone text row at the full card width', () => {
    const html = render(false)
    expect(html).toContain('block w-full px-2.5 py-2 text-left')
    expect(html).toContain('flex w-full flex-col"')
    expect(html).not.toContain('w-fit max-w-full')
    expect(html).not.toContain('flex w-full flex-col items-center')
  })

  it('keeps the in-flow placement on mobile', () => {
    const html = renderPlacement({ mobile: true, panelWidth: 390, top: 56, headerHeight: 40, composerHeight: 120 })
    expect(html).toContain('relative mx-2 mb-2 shrink-0')
    expect(html).not.toContain('justify-center')
    expect(html).not.toContain('bottom:')
    expect(html).toContain('max-height:40%')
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
