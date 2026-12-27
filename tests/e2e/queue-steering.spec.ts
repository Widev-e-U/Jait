import { expect, test } from '@playwright/test'
import path from 'node:path'

for (const width of [390, 1280, 320]) {
  test.describe(`${width}px queue`, () => {
    test.use({ hasTouch: width < 640 })
    test(`queue steering menu dispatches both actions at ${width}px`, async ({ page }) => {
      await page.setViewportSize({ width, height: 900 })
      await page.route('**/api/**', route => route.fulfill({ json: {} }))
      await page.goto(width < 640 ? '/src/e2e-fixtures/index.html?mobile' : '/src/e2e-fixtures/index.html', { waitUntil: 'domcontentloaded' })
      await page.evaluate(() => {
        document.documentElement.classList.toggle('dark', innerWidth !== 1280)
        return import('/src/e2e-fixtures/queue-steering.tsx')
      })
      await expect(page.getByRole('button', { name: 'Stop and send', exact: true })).toBeVisible()
      const composer = page.getByTestId('chat-composer')
      const attach = composer.getByRole('button', { name: 'Attach files' })
      await expect(attach).toHaveCSS('width', width < 640 ? '34px' : '36px')
      const metrics = await page.locator('[data-queue-controls] .queue-action-icon').evaluateAll(buttons => buttons.map(button => {
        const box = button.getBoundingClientRect()
        const icon = button.querySelector('svg')!.getBoundingClientRect()
        return [box.width, box.height, icon.width, icon.height, icon.x + icon.width / 2 - box.x - box.width / 2]
      }))
      const target = (await attach.boundingBox())!
      expect(metrics.length).toBeGreaterThan(4)
      for (const dimensions of metrics) expect(dimensions).toEqual([target.width, target.height, 16, 16, 0])
      const row = page.locator('[data-queue-id="q-selected"]')
      const preview = (await row.getByText('Check the desktop layout too.').boundingBox())!
      expect(preview.y + preview.height).toBeLessThanOrEqual((await row.locator('[data-queue-controls]').boundingBox())!.y)
      await page.locator('main').screenshot({ path: path.resolve(__dirname, `../../.jait/shots/queue-steering-row-${width}.png`) })
      await page.getByRole('button', { name: 'Stop and send', exact: true }).click()
      await expect(page.getByTestId('action')).toHaveText('stop-and-steer:q-pending-steer')
      await page.getByRole('button', { name: 'Steer with message', exact: true }).click()
      await expect(page.getByTestId('action')).toHaveText('steer:q-selected')
      await page.getByRole('button', { name: 'Steering options', exact: true }).click()
      await expect(page.getByRole('menuitem', { name: 'Stop and steer', exact: true })).toBeVisible()
      await page.screenshot({ path: path.resolve(__dirname, `../../.jait/shots/queue-steering-${width}.png`) })
      await page.getByRole('menuitem', { name: 'Stop and steer', exact: true }).click()
      await expect(page.getByTestId('action')).toHaveText('stop-and-steer:q-selected')
      await expect(page.getByRole('menu')).toBeHidden()
      await page.getByRole('button', { name: 'Steering options', exact: true }).focus()
      await page.keyboard.press('Enter')
      await page.getByRole('menuitem', { name: 'Steer', exact: true }).click()
      await expect(page.getByTestId('action')).toHaveText('steer:q-selected')
      await row.getByRole('button', { name: 'Hold queued message' }).click()
      await expect(row.getByText(/Held/)).toBeVisible()
      await row.getByRole('button', { name: 'Unlock queued message' }).click()
      await composer.getByRole('textbox').fill('Test the menus')
      const options = composer.getByRole('button', { name: 'More send options' })
      const primary = composer.getByRole('button', { name: /\(Enter\)/ })
      await expect(options).toBeVisible()
      const { width: w, height: h } = (await primary.boundingBox())!
      expect(await options.boundingBox()).toMatchObject({ width: w, height: h })
      expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(width)
      await page.locator('main').screenshot({ path: path.resolve(__dirname, `../../.jait/shots/queue-composer-draft-${width}.png`) })
      await options.click()
      await page.getByRole('menuitem', { name: /Queue|Steer/ }).click()
      await expect(page.getByTestId('action')).toHaveText(/^(steer|queue):draft$/)
      await row.getByRole('button', { name: 'Ask in parallel' }).click()
      await expect(page.getByTestId('action')).toHaveText('parallel:q-selected')
      await row.getByRole('button', { name: 'Remove from queue' }).click()
      await expect(page.getByTestId('action')).toHaveText('remove:q-selected')
    })
  })
}
