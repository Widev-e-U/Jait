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
