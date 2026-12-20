import path from 'node:path'
import { expect, test } from '@playwright/test'

test('read notifications disappear from the center without a clear step', async ({ page }) => {
  await page.goto('/src/e2e-fixtures/notification-center.html')
  const controls = page.getByRole('button', { name: /^Show all notifications/ })
  await expect(controls).toHaveCount(0)
  await expect(page.getByRole('button', { name: 'Notifications', exact: true })).toBeVisible()

  await page.getByRole('button', { name: 'Add notifications' }).click()
  await expect(page.getByRole('button', { name: 'Notifications, 2 unread', exact: true })).toBeVisible()
  await controls.click()
  await expect(page.getByRole('button', { name: 'Mark "First notification" as read' })).toBeVisible()

  await page.getByRole('button', { name: 'Mark "First notification" as read' }).click()
  await expect(page.getByRole('button', { name: 'Mark "First notification" as read' })).toHaveCount(0)
  await expect(page.getByRole('button', { name: 'Show all notifications, 1 unread' })).toBeVisible()
  await expect(page.getByRole('button', { name: 'Clear', exact: true })).toHaveCount(0)

  await page.getByRole('button', { name: 'Mark "Second notification" as read' }).click()
  await expect(controls).toHaveCount(0)
  await expect(page.getByRole('button', { name: 'Notifications', exact: true })).toBeVisible()
})

for (const width of [390, 1280]) {
  test(`Messenger alerts and notification rows show sender images at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 720 })
    await page.goto('/src/e2e-fixtures/notification-center.html')
    await page.getByRole('button', { name: 'Add Messenger notifications' }).click()
    const alert = page.locator('[data-sonner-toast]').filter({ hasText: 'Alice' })
    const photo = alert.locator('img')
    await expect(photo).toBeVisible()
    const photoBox = (await photo.boundingBox())!
    const titleBox = (await alert.locator('[data-title]').boundingBox())!
    expect(photoBox.x + photoBox.width).toBeLessThan(titleBox.x)
    if (width === 1280) {
      await alert.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/messenger-alert-avatar.png'), animations: 'disabled' })
    }
    await page.getByRole('button', { name: 'Notifications, 2 unread', exact: true }).click()
    const rows = page.getByRole('listitem').filter({ has: page.getByRole('button', { name: /^Mark "/ }) })
    await expect(rows.filter({ hasText: 'Alice' }).locator('img')).toBeVisible()
    await expect(rows.filter({ hasText: 'Project group' }).locator('.lucide-message-circle')).toBeVisible()
    if (width === 1280) {
      await page.getByRole('dialog').screenshot({ path: path.resolve(__dirname, '../../.jait/shots/messenger-notification-rows.png'), animations: 'disabled' })
    }
  })
}

test.describe('mobile notification center', () => {
  test.use({ viewport: { width: 384, height: 800 }, hasTouch: true, deviceScaleFactor: 2 })

  test('a chat reply shows its text in the alert and inbox', async ({ page }) => {
    await page.goto('/src/e2e-fixtures/notification-center.html')
    await page.evaluate(() => document.documentElement.classList.add('dark'))
    await page.getByRole('button', { name: 'Add chat reply' }).click()

    const reply = /^All 13 checks passed/
    const alert = page.locator('[data-sonner-toast]')
    const preview = alert.getByText(reply)
    await expect(preview).toBeVisible()
    await expect(alert.getByText('Response ready')).toHaveCount(0)
    const previewBox = (await preview.boundingBox())!
    const iconBox = (await alert.locator('[data-icon]').boundingBox())!
    const closeBox = (await alert.locator('[data-close-button]').boundingBox())!
    expect(previewBox.x).toBeGreaterThanOrEqual(iconBox.x + iconBox.width)
    expect(previewBox.x + previewBox.width).toBeLessThanOrEqual(closeBox.x)
    await alert.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/chat-reply-fly-in.png'), animations: 'disabled' })

    await page.getByRole('button', { name: 'Notifications, 1 unread', exact: true }).click()
    const inbox = page.locator('[data-notification-inbox]')
    await expect(inbox.getByRole('button', { name: reply })).toBeVisible()
    await expect(inbox.getByText('Response ready')).toHaveCount(0)
    await inbox.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/chat-reply-notification-mobile.png'), animations: 'disabled' })
    await inbox.getByRole('button', { name: /^Mark "All 13 checks passed/ }).click()
    await expect(inbox.getByText('No unread notifications.')).toBeVisible()
  })

  test('agent updates without identity wrap and keep the read action clear of the time', async ({ page }) => {
    await page.goto('/src/e2e-fixtures/notification-center.html')
    await page.evaluate(() => document.documentElement.classList.add('dark'))
    await page.getByRole('button', { name: 'Add agent updates' }).click()
    await page.getByRole('button', { name: 'Notifications, 3 unread', exact: true }).click()
    const inbox = page.locator('[data-notification-inbox]')
    const rows = inbox.locator('.notification-row')
    await expect(rows).toHaveCount(3)
    await expect(rows.locator('button:first-child svg')).toHaveCount(0)
    await inbox.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/notification-center-mobile.png'), animations: 'disabled' })
    const row = rows.first()
    const title = (await row.getByText(/^Queue still frozen/).boundingBox())!
    const time = (await row.getByText('now').boundingBox())!
    const check = (await row.getByRole('button', { name: /^Mark / }).boundingBox())!
    expect(title.height).toBeGreaterThan(20)
    expect(title.x + title.width).toBeLessThan(time.x)
    expect(time.x + time.width).toBeLessThanOrEqual(check.x)
    expect(check.width).toBeGreaterThanOrEqual(44)
    expect(Math.abs(title.y + title.height / 2 - (check.y + check.height / 2))).toBeLessThan(1)
    await inbox.getByRole('button', { name: 'Mark all read' }).click()
    await expect(inbox.getByText('No unread notifications.')).toBeVisible()
  })
})
