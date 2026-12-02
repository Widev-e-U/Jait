import fs from 'node:fs'
import path from 'node:path'
import { test, expect } from '@playwright/test'

const shotsDir = path.resolve(__dirname, '../../.jait/shots')

test('renders streamed OpenUI, then supports local and interactive reply actions', async ({ page }) => {
  await page.goto('/openui-chat.html')
  await expect(page.getByRole('heading', { name: 'Status', exact: true })).toBeVisible()
  await expect(page.getByText('Done', { exact: true })).toBeVisible()
  await expect(page.getByText('Latency by Service', { exact: true })).toBeVisible()
  await page.getByRole('button', { name: 'Finish stream' }).click()
  await expect(page.getByText('After', { exact: true })).toBeVisible()

  fs.mkdirSync(shotsDir, { recursive: true })
  await page.screenshot({ path: path.join(shotsDir, 'openui-showcase.png'), fullPage: true })

  // Local checklist and details interactions
  await page.getByLabel('Review').check()
  await expect(page.getByLabel('Review')).toBeChecked()
  await page.getByText('Notes', { exact: true }).click()
  await expect(page.getByText('Ready to review', { exact: true })).toBeVisible()

  // ActionButton sends a visible chat reply
  await page.getByRole('button', { name: 'Run healthcheck' }).click()
  await expect(page.getByLabel('Sent replies')).toContainText('Run bun run healthcheck')

  // Tab switching and interactive Form submission
  await page.getByRole('tab', { name: 'Configure' }).click()
  await expect(page.getByText('Quick Release Form', { exact: true })).toBeVisible()
  await page.getByLabel('Target branch').fill('release/openui')
  await page.getByLabel('Version bump').selectOption('minor')
  await page.getByRole('button', { name: 'Send choices' }).click()
  await expect(page.getByLabel('Sent replies')).toContainText('Submitted "Quick Release Form":')
  await expect(page.getByLabel('Sent replies')).toContainText('- Target branch: release/openui')
  await expect(page.getByLabel('Sent replies')).toContainText('- Version bump: minor')
  await expect(page.getByLabel('Sent replies')).toContainText('- Run E2E suite: Yes')

  // OpenUI source disclosure
  await page.getByText('OpenUI source').click()
  await expect(page.locator('details pre')).toContainText('root = Panel')
})
