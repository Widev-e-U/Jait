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

test('agent active threads fill the same width when expanded on a phone-sized panel', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  await page.goto('/src/e2e-fixtures/agent-composer-lurk.html?docked&threads')

  const chip = page.getByTestId('agent-active-threads-chip')
  await expect(chip).toBeVisible()
  await expect(chip).toContainText('3 active threads')
  await expect(page.getByTestId('agent-active-threads-card')).toHaveCount(0)
  await page.screenshot({ path: path.join(shots, 'agent-active-threads-mobile-chip.png') })

  const collapsedBounds = await chip.boundingBox()
  await chip.click()
  const card = page.getByTestId('agent-active-threads-card')
  await expect(card).toBeVisible()
  expect(await card.boundingBox()).toMatchObject({ x: collapsedBounds!.x, width: collapsedBounds!.width })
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

test('chat replies only show the status of their own linked work thread', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 })
  await page.route(/\/api\/threads(?:[/?]|$)/, route => {
    const url = new URL(route.request().url())
    if (url.pathname === '/api/threads') {
      return route.fulfill({ json: { threads: [
        { id: 'failed-run', personaAgentId: 'release-agent', status: 'error' },
        { id: 'verified-run', personaAgentId: 'release-agent', status: 'completed' },
      ] } })
    }
    if (url.pathname.endsWith('/runtime')) {
      return route.fulfill({ json: {
        running: false,
        state: url.pathname.includes('failed-run') ? 'failed' : 'completed',
      } })
    }
    return route.fallback()
  })
  await page.goto('/src/e2e-fixtures/persona-message-bubble.html?threadStatus')

  const answer = page.getByTestId('conversation-reply')
  const verified = page.getByTestId('verified-reply')
  const failed = page.getByTestId('failed-reply')
  await expect(failed.getByText('Failed', { exact: true })).toBeVisible()
  await expect(verified.getByText('Done', { exact: true })).toBeVisible()
  await expect(answer.getByRole('link', { name: /conversation/i })).toBeVisible()
  await expect(answer.getByText('Failed', { exact: true })).toHaveCount(0)
  await expect(answer.locator('time')).toHaveCount(0)
  await page.screenshot({ path: path.join(shots, 'message-thread-status.png') })
  const timestamp = verified.locator('time')
  const status = verified.getByRole('button', { name: /release assistant: done/i })
  const workLink = verified.getByRole('link', { name: /work thread/i })
  for (const width of [390, 320]) {
    await page.setViewportSize({ width, height: 844 })
    await expect(timestamp).toBeVisible()
    await expect(timestamp).toHaveAttribute('datetime', '2026-10-06T16:42:00.000Z')
    await expect(status).toBeVisible()
    await expect(workLink).toBeVisible()
    const [timeBox, statusBox, linkBox] = await Promise.all([timestamp.boundingBox(), status.boundingBox(), workLink.boundingBox()])
    expect(timeBox!.y).toBeLessThan(linkBox!.y)
    expect(Math.abs(statusBox!.y + statusBox!.height / 2 - linkBox!.y - linkBox!.height / 2)).toBeLessThan(2)
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(width)
    if (width === 390) await page.screenshot({ path: path.join(shots, 'message-thread-status-mobile.png') })
  }
  await status.click()
  await expect(verified.getByRole('region')).toBeVisible()
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(320)
  await status.press('Escape')
  await page.setViewportSize({ width: 390, height: 844 })
  await page.addStyleTag({ content: 'html { font-size: 200%; }' })
  await expect(timestamp).toBeVisible()
  await expect(workLink).toBeInViewport()
  await expect(status).toBeInViewport()
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(390)
})
