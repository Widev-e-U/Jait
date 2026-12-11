import { resolve } from 'node:path'
import { expect, test } from '@playwright/test'

for (const width of [1280, 390]) {
  test(`provider retry notice shows the live wait at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 900 })
    await page.goto('/src/e2e-fixtures/index.html', { waitUntil: 'domcontentloaded' })
    await page.evaluate(() => import('/src/e2e-fixtures/provider-retry-notice.tsx'))

    const live = page.locator('[data-provider-retry]').first()
    await expect(live).toBeVisible()
    await expect(live).toContainText(/retrying in (30|29)s/)
    await expect(live).toContainText('attempt 1 of 5')
    await expect(live).toContainText('Rate limit exceeded')
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(width)

    const settled = page.getByTestId('provider-retry-settled')
    await expect(settled).toContainText('attempt 3 of 5')
    await expect(settled).toContainText('Recovered answer.')
    const exhausted = page.getByTestId('provider-retry-exhausted')
    await expect(exhausted).toContainText('attempt 5 of 5')
    await expect(exhausted).toContainText('Stopped retrying after 5 attempts')

    if (process.env.JAIT_CAPTURE_PROVIDER_RETRY === '1' && width === 1280) {
      await page.screenshot({ path: resolve(__dirname, '../../.jait/shots/provider-retry-notice.png') })
    }
  })
}
