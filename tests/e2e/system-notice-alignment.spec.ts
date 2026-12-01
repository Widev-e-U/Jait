import { resolve } from 'node:path'
import { expect, test } from '@playwright/test'

for (const width of [1280, 390]) {
  test(`terminal command notices align with user messages at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 900 })
    await page.goto('/src/e2e-fixtures/index.html', { waitUntil: 'domcontentloaded' })
    await page.evaluate(() => import('/src/e2e-fixtures/system-notice-alignment.tsx'))

    const shortNotice = page.getByText('Terminal command result · #tty1 finished in ~5s (exit 0) · terminal tty1, execution run-1.', { exact: true })
    const longNotice = page.getByText(/^Terminal command completed: /)
    await expect(shortNotice).toBeVisible()
    await expect(longNotice).toHaveCSS('text-align', 'right')

    const userRow = await page.locator('[data-message-from="user"]').first().boundingBox()
    expect(userRow).not.toBeNull()
    for (const notice of [shortNotice, longNotice]) {
      const box = await notice.boundingBox()
      expect(box).not.toBeNull()
      expect(Math.abs(box!.x + box!.width - (userRow!.x + userRow!.width))).toBeLessThan(1)
      expect(box!.width).toBeLessThanOrEqual(userRow!.width * 0.85 + 1)
    }
    const lineHeight = await longNotice.evaluate((element) => parseFloat(getComputedStyle(element).lineHeight))
    expect((await longNotice.boundingBox())!.height).toBeGreaterThan(lineHeight * 2)
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(width)

    await page.getByText('2 terminal command results · 1 failed or cancelled').click()
    await expect(page.getByText('Terminal command result · #tty1 failed in ~9s (exit 1) · terminal tty1, execution run-3.')).toBeVisible()
  })
}


test('terminal command result appears between the assistant updates', async ({ page }) => {
  await page.setViewportSize({ width: 900, height: 720 })
  await page.goto('/src/e2e-fixtures/index.html', { waitUntil: 'domcontentloaded' })
  await page.evaluate(() => import('/src/e2e-fixtures/system-notice-alignment.tsx'))

  const timeline = page.getByTestId('terminal-notice-timeline')
  const before = timeline.getByText('The build is running.', { exact: true })
  const notice = timeline.getByText(/^Terminal command result .*execution run-4\.$/)
  const after = timeline.getByText('The build passed. I’ll check the output next.', { exact: true })
  await expect(notice).toBeVisible()
  expect((await before.boundingBox())!.y).toBeLessThan((await notice.boundingBox())!.y)
  expect((await notice.boundingBox())!.y).toBeLessThan((await after.boundingBox())!.y)

  if (process.env.JAIT_CAPTURE_TERMINAL_ORDER === '1') {
    await timeline.screenshot({ path: resolve(__dirname, '../../.jait/shots/terminal-notice-order.png'), animations: 'disabled' })
  }
})
