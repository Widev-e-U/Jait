import { test, expect } from '@playwright/test'

test('team conversation follows content growth, lets readers detach, and resumes on jump', async ({ page }) => {
  test.setTimeout(90_000)
  await page.route('**/api/auth/refresh', route => route.fulfill({ status: 401, json: {} }))
  await page.emulateMedia({ reducedMotion: 'reduce' })
  const makeMessage = (id: number) => ({
    id: String(id), roomId: 'fixture-room',
    sender: { kind: 'agent', id: 'lead', name: 'Actual agent', avatar: 'Atlas' },
    content: 'Message ' + id + '\n' + 'Earlier output for reading. '.repeat(10),
    // Six minutes apart: outside the shared 5-minute messenger grouping
    // window, so each bubble is its own run and shows sender and avatar.
    kind: 'discussion', recipientIds: [], createdAt: new Date(Date.UTC(2026, 9, 7, 9, 0) + id * 6 * 60_000).toISOString(), depth: 0,
  })
  const messages = Array.from({ length: 200 }, (_, i) => makeMessage(i))
  await page.route(/\/api\/team-rooms\/fixture-room(?:\?|$)/, route => route.fulfill({ json: {
    room: { id: 'fixture-room', name: 'Scroll room', rootAgentId: 'lead', goal: null },
    members: [{ id: 'lead', name: 'Actual agent', avatar: 'Atlas' }], messages, deliveries: [],
  } }))
  await page.goto('/team-chat.html')
  const log = page.getByRole('log', { name: 'Team conversation' })
  const distance = () => log.evaluate(el => el.scrollHeight - el.scrollTop - el.clientHeight)
  await expect(page.getByTestId('team-message').last()).toContainText('Message 199')
  expect(await page.getByTestId('team-message').count()).toBeLessThan(50)
  await expect.poll(distance).toBeLessThan(5)
  await log.hover()
  await page.mouse.wheel(0, -700)
  await expect.poll(distance).toBeGreaterThan(100)
  const readingTop = await log.evaluate(el => el.scrollTop)
  messages.push(makeMessage(200))
  await expect.poll(() => messages.length).toBe(201)
  await page.waitForTimeout(2500)
  expect(await page.getByTestId('team-message').count()).toBeLessThan(50)
  expect(Math.abs((await log.evaluate(el => el.scrollTop)) - readingTop)).toBeLessThan(5)
  const jump = page.getByRole('button', { name: 'Scroll to latest message' })
  await expect(jump).toBeVisible()
  await jump.click()
  await expect.poll(distance).toBeLessThan(5)
  messages[200].content += '\n' + 'Incremental output keeps the actual sender.\n'.repeat(12)
  await expect(page.getByTestId('team-message').last()).toContainText('Incremental output')
  await expect.poll(distance).toBeLessThan(5)
  await expect(page.getByTestId('team-message').last().getByText('Actual agent', { exact: true })).toBeVisible()
  await expect(page.getByTestId('team-message').last().locator('.agent-creature')).toHaveCount(1)
})
