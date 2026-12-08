import { test, expect } from '@playwright/test'

test('team milestones share a row and goal details persist independently per room', async ({ page }) => {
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
  expect(secondBox.y).toBeCloseTo(firstBox.y)
  expect(secondBox.x).toBeGreaterThan(firstBox.x)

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
