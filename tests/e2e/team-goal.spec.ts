import path from 'node:path'
import { test, expect } from '@playwright/test'

test('team milestones stack vertically and goal details persist independently per room', async ({ page }) => {
  test.setTimeout(90_000)
  await page.setViewportSize({ width: 1060, height: 720 })
  await page.route('**/api/auth/refresh', route => route.fulfill({ status: 401, json: {} }))
  await page.emulateMedia({ reducedMotion: 'reduce' })
  await page.route('**/api/team-rooms/*', route => {
    const id = new URL(route.request().url()).pathname.split('/').pop()
    return route.fulfill({ json: {
      room: { id, name: 'Goal room', rootAgentId: 'lead', goal: {
        status: 'active', description: 'Inspect this sprint goal', criteria: ['Verify membership', 'Verify keyboard access'],
      } },
      members: [], messages: [], deliveries: [],
    } })
  })
  await page.goto('/team-chat.html?roomId=goal-one')
  const goal = page.getByRole('region', { name: 'Team goal' })
  const milestones = goal.getByRole('region', { name: 'Goal milestones' })
  const first = milestones.getByRole('button', { name: 'Verify membership' })
  const second = milestones.getByRole('button', { name: 'Verify keyboard access' })
  await expect(first).toBeVisible()
  await expect(second).toBeVisible()
  const firstBox = (await first.boundingBox())!
  const secondBox = (await second.boundingBox())!
  // Vertical stack: the second step sits below the first (arrow between them),
  // aligned to the same left edge instead of sharing a truncated row.
  expect(secondBox.y).toBeGreaterThan(firstBox.y + firstBox.height)
  expect(secondBox.x).toBeCloseTo(firstBox.x)
  const milestonesBox = (await milestones.boundingBox())!
  const arrow = milestones.locator('svg.lucide-arrow-down')
  await expect(arrow).toHaveCount(1)
  const arrowBox = (await arrow.boundingBox())!
  const arrowCenterX = arrowBox.x + arrowBox.width / 2
  const milestonesCenterX = milestonesBox.x + milestonesBox.width / 2
  expect(Math.abs(arrowCenterX - milestonesCenterX)).toBeLessThan(2)
  expect(arrowBox.y).toBeGreaterThan(firstBox.y + firstBox.height - 1)
  expect(arrowBox.y).toBeLessThan(secondBox.y)
  await goal.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/team-milestones-vertical.png') })

  const collapse = goal.getByRole('button', { name: 'Collapse goal card' })
  const expand = goal.getByRole('button', { name: 'Expand goal card' })
  const description = goal.getByText('Inspect this sprint goal')
  await expect(description).toBeVisible()
  await second.click()
  await expect(second).toHaveAttribute('aria-pressed', 'true')
  await collapse.focus()
  await page.keyboard.press('Enter')
  await expect(description).toBeHidden()
  await page.reload()
  await expect(expand).toBeVisible()
  await page.goto('/team-chat.html?roomId=goal-two')
  await expect(collapse).toBeVisible()
  await page.goto('/team-chat.html?roomId=goal-one')
  await expect(expand).toBeVisible()
  await expand.click()
  await expect(description).toBeVisible()
  await page.reload()
  await expect(collapse).toBeVisible()
})

test('working agents card floats in the right gutter with only this room working members', async ({ page }) => {
  test.setTimeout(90_000)
  await page.setViewportSize({ width: 1800, height: 900 })
  await page.route('**/api/auth/refresh', route => route.fulfill({ status: 401, json: {} }))
  await page.emulateMedia({ reducedMotion: 'reduce' })
  await page.route('**/api/threads/*/runtime', route => {
    const threadId = new URL(route.request().url()).pathname.split('/').at(-2)
    const state = threadId === 'review' ? 'running' : threadId === 'direct' ? 'waiting' : 'idle'
    return route.fulfill({ json: { state, running: state === 'running', startedAt: null } })
  })
  await page.route('**/api/team-rooms/*', route => {
    const now = Date.now()
    const at = (minutesAgo: number) => new Date(now - minutesAgo * 60_000).toISOString()
    const sender = (id: string, name: string) => ({ kind: 'agent', id, name, avatar: 'Nova' })
    return route.fulfill({ json: {
      room: { id: 'working-room', name: 'Working room', rootAgentId: 'captain', goal: {
        status: 'active', description: 'Inspect this sprint goal', criteria: ['Verify membership', 'Verify keyboard access'],
      } },
      members: [
        { id: 'bugzilla', name: 'Bugzilla', avatar: 'Nova', providerId: 'opencode-go', model: null, chatThreadId: 'review' },
        { id: 'captain', name: 'Captain Standup', avatar: 'Nova', providerId: 'opencode-go', model: null, chatThreadId: 'direct' },
        { id: 'deploy', name: 'Deploy McDuck', avatar: 'Nova', providerId: 'opencode-go', model: null, chatThreadId: 'deploy-thread' },
        { id: 'lord', name: 'Lord Backlog', avatar: 'Nova', providerId: 'opencode-go', model: null },
      ],
      messages: [
        { id: 'm1', roomId: 'working-room', sender: sender('deploy', 'Deploy McDuck'), content: 'Validation complete', kind: 'result', recipientIds: [], createdAt: at(5), depth: 0 },
        { id: 'm2', roomId: 'working-room', sender: sender('bugzilla', 'Bugzilla'), content: 'Independent review running now', kind: 'result', recipientIds: [], createdAt: at(5), depth: 0 },
        { id: 'm3', roomId: 'working-room', sender: sender('captain', 'Captain Standup'), content: 'Correction applied', kind: 'result', recipientIds: [], createdAt: at(40), depth: 0 },
      ],
      deliveries: [
        { id: 'd1', roomId: 'working-room', messageId: 'm2', agentId: 'bugzilla', sessionId: '', threadId: 'review', status: 'running', error: null },
        { id: 'd2', roomId: 'working-room', messageId: 'm1', agentId: 'deploy', sessionId: '', threadId: 'deploy-thread', status: 'completed', error: null },
      ],
    } })
  })
  await page.goto('/team-chat.html?roomId=working-room')
  const card = page.getByRole('region', { name: 'Working agents' })
  await expect(card).toBeVisible()
  await expect(card).toContainText('Bugzilla')
  await expect(card).toContainText('Captain Standup')
  await expect(card).not.toContainText('Deploy McDuck')
  await expect(card).not.toContainText('Lord Backlog')
  await expect(card.locator('[data-agent-state="running"]')).toHaveCount(1)
  await expect(card.getByRole('link', { name: 'Bugzilla, Working' })).toHaveAttribute('href', '/threads?threadId=review')
  await expect(card).toContainText('5m ago')
  // The card floats on the right while milestones float on the left.
  const cardBox = (await card.boundingBox())!
  const goalBox = (await page.getByRole('region', { name: 'Team goal' }).boundingBox())!
  expect(cardBox.x).toBeGreaterThan(900)
  expect(goalBox.x).toBeLessThan(400)
  // Milestone number badges are vertically centered in their rows.
  const firstMilestone = page.getByRole('region', { name: 'Team goal' }).getByRole('button', { name: 'Verify membership' })
  const milestoneBox = (await firstMilestone.boundingBox())!
  const badgeBox = (await firstMilestone.locator('span[aria-hidden="true"]').first().boundingBox())!
  expect(Math.abs(badgeBox.y + badgeBox.height / 2 - (milestoneBox.y + milestoneBox.height / 2))).toBeLessThan(1.5)
  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/team-working-agents-desktop.png') })
})
