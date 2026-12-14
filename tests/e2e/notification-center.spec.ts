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
