import path from 'node:path'
import { test, expect } from '@playwright/test'

test('pasted images with the same clipboard filename survive repeated and batch pastes', async ({ page }) => {
  let submitted: { attachments: Array<{ name: string; data: string; mimeType: string }> } | undefined
  await page.route('**/api/team-rooms/*', route => route.fulfill({ json: {
    room: { id: 'fixture-room', name: 'Paste team', rootAgentId: 'lead' },
    members: [], messages: [], deliveries: [],
  } }))
  await page.route('**/api/team-rooms/fixture-room/messages', async route => {
    submitted = route.request().postDataJSON()
    await route.fulfill({ json: { message: { id: 'sent' } } })
  })
  await page.goto('/team-chat.html', { waitUntil: 'domcontentloaded' })
  const input = page.locator('[contenteditable="true"]')
  await expect(input).toBeEnabled()
  const paste = async (colors: string[]) => input.evaluate(async (element, colors) => {
    const clipboardData = new DataTransfer()
    for (const color of colors) {
      const canvas = document.createElement('canvas')
      canvas.width = canvas.height = 2
      const context = canvas.getContext('2d')!
      context.fillStyle = color
      context.fillRect(0, 0, 2, 2)
      const blob = await new Promise<Blob>(resolve => canvas.toBlob(blob => resolve(blob!)))
      clipboardData.items.add(new File([blob], 'image.png', { type: 'image/png' }))
    }
    element.dispatchEvent(new ClipboardEvent('paste', { clipboardData, bubbles: true, cancelable: true }))
  }, colors)
  await paste(['red'])
  await expect(page.getByRole('button', { name: 'Remove image.png', exact: true })).toBeVisible()
  await paste(['blue'])
  await expect(page.getByRole('button', { name: 'Remove image (2).png', exact: true })).toBeVisible()
  await paste(['green', 'yellow'])
  await expect(page.getByRole('button', { name: 'Remove image (4).png', exact: true })).toBeVisible()
  await page.getByRole('button', { name: 'Remove image (2).png', exact: true }).click()
  await expect(page.getByRole('button', { name: 'Remove image.png', exact: true })).toBeVisible()
  await expect(page.getByRole('button', { name: 'Remove image (3).png', exact: true })).toBeVisible()
  await page.getByRole('button', { name: 'Send message', exact: true }).click()
  await expect.poll(() => submitted?.attachments.length).toBe(3)
  expect(submitted!.attachments.map(file => file.name)).toEqual(['image.png', 'image (3).png', 'image (4).png'])
  expect(new Set(submitted!.attachments.map(file => file.data)).size).toBe(3)
  expect(submitted!.attachments.every(file => file.mimeType === 'image/png')).toBe(true)
})

test('long team goals stay compact and scroll without crowding the conversation', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  await page.route('**/api/team-rooms/*', route => route.fulfill({ json: {
    room: { id: 'fixture-room', name: 'Compact team', rootAgentId: 'lead', goal: {
      status: 'active', description: 'A detailed sprint goal. '.repeat(50),
      criteria: Array.from({ length: 12 }, (_, index) => 'Criterion ' + index + ': ' + 'Detailed acceptance requirement. '.repeat(12)),
    } },
    members: [], messages: [], deliveries: [],
  } }))
  await page.goto('/team-chat.html', { waitUntil: 'domcontentloaded' })
  // Team goals reuse the loop chat goal card, collapsed by default on mobile.
  const goal = page.getByRole('region', { name: 'Team goal' })
  const toggle = goal.getByRole('button', { name: 'Expand goal card' })
  await expect(toggle).toBeVisible()
  await expect(toggle).toContainText('0/12')
  const milestones = goal.getByRole('region', { name: 'Goal milestones' })
  const steps = milestones.getByRole('listitem')
  await expect(steps).toHaveCount(12)
  const first = (await steps.nth(0).getByRole('button').boundingBox())!
  const second = (await steps.nth(1).getByRole('button').boundingBox())!
  expect(second.y).toBeCloseTo(first.y)
  expect(second.x).toBeGreaterThan(first.x + first.width)
  const overflow = await milestones.evaluate(el => ({
    horizontal: el.scrollWidth - el.clientWidth,
    vertical: el.scrollHeight - el.clientHeight,
  }))
  expect(overflow.horizontal).toBeGreaterThan(0)
  expect(overflow.vertical).toBe(0)
  await goal.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/team-milestones-mobile.png') })
  await toggle.click()
  await expect(goal.getByRole('button', { name: 'Collapse goal card' })).toBeVisible()
  // The card is capped at 40% of the 844px viewport and scrolls internally.
  expect((await goal.boundingBox())!.height).toBeLessThan(844 * 0.4 + 1)
  expect(await goal.evaluate(el => el.scrollHeight > el.clientHeight)).toBe(true)
  await expect(goal.getByRole('button', { name: /pause|resume/i })).toHaveCount(0)
  await expect(page.locator('[contenteditable="true"]')).toBeVisible()
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(390)
})
