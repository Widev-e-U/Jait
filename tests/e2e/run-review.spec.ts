import path from 'node:path'
import { expect, test } from '@playwright/test'

for (const width of [1100, 390]) test(`review evidence and export at ${width}px`, async ({ page }) => {
  await page.setViewportSize({ width, height: 940 })
  await page.route('**/api/**', route => route.fulfill({ json: {} }))
  await page.route('**/api/sessions/sample/review', route => route.fulfill({ json: {
    state: 'interrupted', requests: [2200, 1740].map((tokens, i) => ({
      at: 1735689600000 + i * 12000, model: 'local', backend: 'ollama', tokens, compactedBytes: i * 3200,
      composition: { bytes: { instructions: 1300, dynamic: 350, schemas: 1260, user: 142, assistant: 517, results: 2030 }, largestResults: [['jait.terminal', 2030]] },
    })),
  } }))
  await page.goto('/src/e2e-fixtures/run-review.html')
  await page.getByRole('button', { name: /Review run/ }).click()
  await expect(page.getByText(/1,740 estimated tokens/)).toBeVisible()
  await page.getByRole('combobox').last().selectOption('Contradicts')
  await page.getByText(/jait.terminal · Failed/).click()
  await expect(page.getByText(/Empty date fixture failed/)).toBeVisible()
  const dialog = page.getByRole('dialog')
  expect(await dialog.evaluate(el => el.scrollWidth <= el.clientWidth)).toBe(true)
  await page.screenshot({path: path.resolve(__dirname, `../../.jait/shots/run-review-${width}.png`)})
  const download = page.waitForEvent('download')
  await page.getByRole('button', { name: 'Export report' }).click()
  await (await download).saveAs(path.resolve(__dirname, `../../.jait/artifacts/run-review-${width}.json`))
})
