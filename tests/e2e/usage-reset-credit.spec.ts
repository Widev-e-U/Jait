import path from 'node:path'
import { expect, test } from '@playwright/test'

test('Codex usage modal spends a reset only after confirmation', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 844 })
  let posts: unknown[] = []
  let spent = false
  await page.route('**/api/provider-usage/summary*', route => route.fulfill({ json: {
    generatedAt: new Date().toISOString(),
    profiles: [{
      id: 'codex-1', providerType: 'codex', providerLabel: 'Codex', profileLabel: 'Work', locationLabel: 'Gateway profile', error: null,
      quotas: [{
        accountId: 'codex-1', providerType: 'codex', rateLimitType: 'five_hour', utilization: spent ? 0 : 1,
        resetsAt: '2026-10-15T10:00:00Z', updatedAt: new Date().toISOString(), models: [], credits: null,
        resetCredits: spent ? { availableCount: 0, credits: [] } : { availableCount: 1, credits: [{ id: 'c1', status: 'available' }] },
      }],
    }],
  } }))
  await page.route('**/api/provider-usage/codex/codex-1/reset-credit', async route => {
    posts.push(route.request().postDataJSON())
    spent = true
    await route.fulfill({ json: { outcome: 'reset' } })
  })
  await page.goto('/', { waitUntil: 'domcontentloaded' })
  await page.evaluate(() => import('/src/e2e-fixtures/ollama-usage-setup.tsx'))
  const dialog = page.getByRole('dialog')
  await dialog.getByRole('button', { name: 'Use reset', exact: true }).click()
  await expect(dialog.getByText('Spend one reset and clear your limits now?')).toBeVisible()
  expect(posts).toHaveLength(0)
  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/usage-reset-confirm.png') })
  await dialog.getByRole('button', { name: 'Cancel', exact: true }).click()
  expect(posts).toHaveLength(0)
  await dialog.getByRole('button', { name: 'Use reset', exact: true }).click()
  await dialog.getByRole('button', { name: 'Confirm', exact: true }).click()
  await expect(dialog.getByRole('status')).toBeVisible()
  expect(posts).toHaveLength(1)
  expect(posts[0]).toHaveProperty('idempotencyKey')
  await expect(dialog.getByRole('button', { name: 'Use reset', exact: true })).toHaveCount(0)
  posts = []
})
