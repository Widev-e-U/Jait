import { expect, test } from '@playwright/test'
import path from 'node:path'

for (const mobile of [false, true]) {
  test.describe(mobile ? 'touch' : 'keyboard', () => {
    test.use({ hasTouch: mobile, viewport: mobile ? { width: 393, height: 851 } : { width: 1280, height: 800 } })

    test('team activity distinguishes work from approval and links to the threads', async ({ page }) => {
      await page.emulateMedia({ reducedMotion: 'reduce' })
      await page.route('**/api/threads/*/runtime', route => route.fulfill({ json: {
        state: route.request().url().includes('/review/') ? 'waiting' : 'running',
        running: true,
        startedAt: null,
      } }))
      await page.goto('/src/e2e-fixtures/index.html')
      await page.evaluate(() => import('/src/e2e-fixtures/team-activity.tsx'))
      const chip = page.getByRole('button', { name: 'Team activity, 1 working, 1 waiting' })
      if (mobile) await chip.tap()
      else await page.keyboard.press('Tab')
      const panel = page.getByRole('dialog', { name: 'Team activity' })
      await expect(panel).toBeVisible()
      await expect(panel.getByText('Waiting for you')).toBeVisible()
      await expect(panel.getByText('Working', { exact: true })).toBeVisible()
      const link = panel.getByRole('link', { name: 'Review the patch' })
      await expect(link).toHaveAttribute('href', '/threads?threadId=review')
      const bounds = await panel.boundingBox()
      const composer = await page.getByRole('textbox', { name: 'Message' }).boundingBox()
      expect(bounds!.y + bounds!.height).toBeLessThan(composer!.y)
      await page.screenshot({ path: path.resolve(__dirname, `../../.jait/shots/team-activity-${mobile ? 'mobile' : 'desktop'}.png`) })
      if (!mobile) {
        await page.keyboard.press('ArrowDown')
        await expect(link).toBeFocused()
        await page.keyboard.press('Escape')
        await expect(panel).toBeHidden()
        await expect(chip).toBeFocused()
      }
    })
  })
}
