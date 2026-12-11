import { expect, test } from '@playwright/test'
import path from 'node:path'

const shots = path.resolve(__dirname, '../../.jait/shots')

test('agent chat shows its active threads sidecard and opens a thread on click', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 })
  await page.goto('/src/e2e-fixtures/agent-composer-lurk.html?docked&threads')

  const card = page.getByTestId('agent-active-threads-card')
  await expect(card).toBeVisible()
  await expect(card.getByRole('heading', { name: 'Active threads' })).toBeVisible()
  await expect(card.getByRole('button', { name: /Release readiness/ })).toBeVisible()
  await expect(card.getByRole('button', { name: /Audit the notification deck/ })).toBeVisible()
  await expect(card.getByRole('button', { name: /Check the local deploy proof/ })).toBeVisible()
  await expect(page.getByText('Loading chat…')).toBeHidden()
  await page.screenshot({ path: path.join(shots, 'agent-active-threads-desktop.png') })

  await card.getByRole('button', { name: /Release readiness/ }).click()
  const opened = await page.evaluate(() => (window as unknown as { __openedAgentThread?: string }).__openedAgentThread)
  expect(opened).toBe('fixture-thread-1')
})

test('agent active threads collapse to a chip on a phone-sized panel', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  await page.goto('/src/e2e-fixtures/agent-composer-lurk.html?docked&threads')

  const chip = page.getByTestId('agent-active-threads-chip')
  await expect(chip).toBeVisible()
  await expect(chip).toContainText('3 active threads')
  await expect(page.getByTestId('agent-active-threads-card')).toHaveCount(0)
  await page.screenshot({ path: path.join(shots, 'agent-active-threads-mobile-chip.png') })

  await chip.click()
  await expect(page.getByTestId('agent-active-threads-card')).toBeVisible()
  await expect(page.getByRole('button', { name: /Release readiness/ })).toBeVisible()
  await expect(page.getByText('Loading chat…')).toBeHidden()
  await page.screenshot({ path: path.join(shots, 'agent-active-threads-mobile.png') })
})

test('Recent spins the agent avatar while its thread runs', async ({ page }) => {
  await page.setViewportSize({ width: 800, height: 1000 })
  await page.goto('/src/e2e-fixtures/index.html?recentRunning=1')
  await page.evaluate(() => import('/src/e2e-fixtures/session-selector-show-more.tsx'))

  const sidebar = page.getByRole('complementary', { name: 'Projects and chats' })
  await expect(sidebar.getByText('Release assistant', { exact: true })).toBeVisible()
  await expect(sidebar.locator('.agent-creature-working')).toBeVisible()
  await sidebar.screenshot({ path: path.join(shots, 'recent-agent-running.png') })
})
