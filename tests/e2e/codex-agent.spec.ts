import { resolve } from 'node:path'
import { test, expect } from '@playwright/test'

test('shows Codex workers separately and updates the same card after a wait', async ({ page }) => {
  await page.goto('/codex-agent-fixture.html')
  const workers = page.getByRole('list', { name: 'Sub-agents' })
  const projectWorker = workers.getByRole('listitem').filter({ hasText: 'Inspect the project' })
  const reviewWorker = workers.getByRole('listitem').filter({ hasText: 'Review the test coverage' })
  await expect(workers.getByRole('listitem')).toHaveCount(1)
  await expect(projectWorker).toContainText('Starting')

  const projectButton = projectWorker.getByRole('button', { name: /Sub-agent Inspect the project/ })
  await projectButton.focus()
  await page.keyboard.press('Enter')
  await expect(projectButton).toHaveAttribute('aria-expanded', 'true')
  await page.getByRole('button', { name: 'Finish spawn operation' }).click()
  await expect(workers.getByRole('listitem')).toHaveCount(2)
  await expect(projectButton).toHaveAttribute('aria-expanded', 'true')
  await expect(projectWorker).toContainText('Running')
  await expect(projectWorker).toContainText('Inspecting files')
  await expect(reviewWorker).toContainText('Running')
  await expect(workers.locator('svg.lucide-network')).toHaveCount(2)
  await expect(page.getByText('Waiting for sub-agents', { exact: true })).toHaveCount(0)

  await page.getByRole('button', { name: 'Finish wait operation' }).click()
  await expect(workers.getByRole('listitem')).toHaveCount(2)
  await expect(projectWorker).toContainText('Completed')
  await expect(projectWorker.locator('strong')).toHaveText('Project inspected.')
  await expect(reviewWorker).toContainText('Running')
  await expect(page.getByText('Finished waiting for sub-agents', { exact: true })).toHaveCount(0)
  await expect(page.getByText('I’ll check the project structure while they work.')).toBeVisible()
  await expect(page.getByTestId('usage-receipt')).toContainText('60 cache reads')
  await expect(page.getByTestId('usage-receipt')).toContainText('20 cache writes')
  await expect(page.getByTestId('usage-receipt')).toContainText('0.01 USD estimated from configured rates')

  if (process.env.JAIT_CAPTURE_SUB_AGENT_ACTIVITY === '1') {
    await page.evaluate(() => document.documentElement.classList.add('dark'))
    for (const width of [720, 390, 320]) {
      await page.setViewportSize({ width, height: 800 })
      await expect(workers).toBeVisible()
      expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(width)
      if (width !== 320) {
        await page.getByTestId('sub-agent-activity').screenshot({
          path: resolve(__dirname, `../../.jait/shots/sub-agent-cards-${width}.png`),
          animations: 'disabled',
        })
      }
    }
  }

  await projectWorker.getByText('Activity', { exact: true }).click()
  await expect(projectWorker.getByText('Sub-agent started', { exact: true })).toBeVisible()
  await expect(projectWorker.getByText('Finished waiting for sub-agents', { exact: true })).toBeVisible()
})

test('renders replayed workers and keeps a wait without a worker report as a tool call', async ({ page }) => {
  await page.goto('/codex-agent-fixture.html?legacy')
  const workers = page.getByRole('list', { name: 'Sub-agents' })
  await expect(workers.getByRole('listitem')).toHaveCount(2)
  const projectWorker = workers.getByRole('listitem').filter({ hasText: 'Inspect the project' })
  await expect(projectWorker).toContainText('Completed')
  await projectWorker.getByRole('button', { name: /Sub-agent Inspect the project/ }).click()
  await expect(projectWorker).toContainText('No broken imports found.')
  const label = 'Finished waiting for sub-agents'
  await expect(page.getByText(label, { exact: true })).toBeVisible()
  await expect(page.getByRole('button', { name: label })).toHaveCount(0)
})
