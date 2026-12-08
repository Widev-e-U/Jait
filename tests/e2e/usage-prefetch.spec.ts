import path from 'node:path'
import { expect, test } from '@playwright/test'

for (const width of [390, 1280]) {
  test(`prepares usage before opening and pauses while hidden at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 844 })
    let liveRequests = 0
    let snapshotRequests = 0
    let percent = 0.42
    await page.route('**/api/provider-usage/summary*', route => {
      const cached = new URL(route.request().url()).searchParams.get('refresh') === '0'
      if (cached) snapshotRequests += 1
      else liveRequests += 1
      return route.fulfill({ json: { generatedAt: new Date().toISOString(), profiles: [{
        id: 'codex', providerType: 'codex', providerLabel: 'Codex', profileLabel: 'Personal',
        locationLabel: 'Gateway profile', error: null,
        quotas: [{ accountId: 'codex', providerType: 'codex', rateLimitType: 'five_hour',
          utilization: cached ? 0.1 : percent, updatedAt: new Date().toISOString(), models: [], credits: null }],
      }] } })
    })
    await page.goto('/src/e2e-fixtures/index.html')
    await page.clock.install()
    await page.evaluate(() => import('/src/e2e-fixtures/usage-prefetch.tsx'))
    await expect.poll(() => liveRequests).toBe(1)
    expect(snapshotRequests).toBe(1)
    await expect(page.getByRole('dialog')).toHaveCount(0)
    await page.getByRole('button', { name: 'Show usage' }).click()
    await expect(page.getByText('42% used', { exact: true })).toBeVisible()
    await expect(page.getByTestId('usage-modal-loading')).toHaveCount(0)
    expect(liveRequests).toBe(1)
    await page.screenshot({ path: path.resolve(__dirname, `../../.jait/shots/usage-prefetched-${width}.png`) })
    await page.getByRole('button', { name: 'Close', exact: true }).click()
    await page.evaluate(() => {
      Object.defineProperty(document, 'visibilityState', { configurable: true, value: 'hidden' })
      document.dispatchEvent(new Event('visibilitychange'))
    })
    percent = 0.51
    await page.clock.runFor(6 * 60_000)
    expect(liveRequests).toBe(1)
    await page.evaluate(() => {
      Object.defineProperty(document, 'visibilityState', { configurable: true, value: 'visible' })
      document.dispatchEvent(new Event('visibilitychange'))
    })
    await expect.poll(() => liveRequests).toBe(2)
    await page.getByRole('button', { name: 'Show usage' }).click()
    await expect(page.getByText('51% used', { exact: true })).toBeVisible()
    expect(liveRequests).toBe(2)
    // A visible idle tab does not periodically refresh. User activity can refresh stale usage.
    await page.clock.runFor(11 * 60_000)
    expect(liveRequests).toBe(2)
    await page.locator('body').dispatchEvent('pointerdown', { bubbles: true })
    await expect.poll(() => liveRequests).toBe(3)
  })
}

test('switches duplicate Codex profiles by device and shows the weekly-only plan', async ({ page }) => {
  await page.setViewportSize({ width: 900, height: 720 })
  await page.emulateMedia({ colorScheme: 'dark' })
  const generatedAt = new Date().toISOString()
  const gateway = {
    id: 'codex-gateway', providerType: 'codex', providerLabel: 'Codex', profileLabel: 'Privat',
    nodeId: 'gateway', nodeName: 'Gateway', locationLabel: 'Gateway profile', planType: 'prolite', error: null,
    quotas: [{ accountId: 'codex-gateway', providerType: 'codex', rateLimitType: 'seven_day',
      utilization: 0, updatedAt: generatedAt, models: [], credits: null }],
  }
  await page.route('**/api/provider-usage/summary*', route => route.fulfill({ json: {
    generatedAt,
    profiles: [gateway, {
      ...gateway, id: 'codex-windows', nodeId: 'windows', nodeName: 'Windows PC', locationLabel: 'Remote profile', planType: 'plus',
      quotas: [{ ...gateway.quotas[0], accountId: 'codex-windows', rateLimitType: 'five_hour', utilization: 0.1 }],
    }, {
      ...gateway, id: 'claude-gateway', providerType: 'claude-code', providerLabel: 'Claude Code', profileLabel: 'Work',
      planType: null, quotas: [],
    }],
  } }))
  await page.goto('/src/e2e-fixtures/index.html')
  await page.evaluate(() => import('/src/e2e-fixtures/usage-prefetch.tsx'))
  await page.getByRole('button', { name: 'Show usage' }).click()

  const dialog = page.getByRole('dialog')
  await expect(dialog.getByRole('tab', { name: 'Gateway' })).toHaveAttribute('aria-selected', 'true')
  await expect(dialog.getByRole('button', { name: /Codex Privat/ })).toHaveCount(1)
  await expect(dialog.getByText('Pro Lite', { exact: true })).toBeVisible()
  await expect(dialog.getByText('Weekly limit', { exact: true })).toBeVisible()
  await expect(dialog.getByText('0% used', { exact: true })).toBeVisible()
  await expect(dialog.getByText('5-hour limit', { exact: true })).toHaveCount(0)
  await dialog.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/provider-usage-devices.png'), animations: 'disabled' })

  await dialog.getByRole('button', { name: 'Claude Code Work' }).click()
  await dialog.getByRole('tab', { name: 'Windows PC' }).click()
  await expect(dialog.getByRole('button', { name: /Codex Privat/ })).toHaveCount(1)
  await expect(dialog.getByRole('button', { name: 'Claude Code Work' })).toHaveCount(0)
  await expect(dialog.getByText('Codex · Windows PC', { exact: true })).toBeVisible()
  await expect(dialog.getByText('10% used', { exact: true })).toBeVisible()
  await dialog.getByRole('tab', { name: 'Gateway' }).click()
  await expect(dialog.getByRole('button', { name: 'Claude Code Work' })).toHaveAttribute('aria-pressed', 'true')
})

test('Refresh reloads every provider at once with a spinner on each, every time', async ({ page }) => {
  await page.setViewportSize({ width: 900, height: 720 })
  const rounds = [[0.2, 0.3, 0.1, 0.4], [0.45, 0.6, 0.15, 0.5], [0.5, 0.65, 0.2, 0.55]]
  const summary = (round: number) => {
    const updatedAt = new Date().toISOString()
    const profile = (index: number, id: string, providerType: string, providerLabel: string, profileLabel: string, nodeId = 'gateway') => ({
      id, providerType, providerLabel, profileLabel, nodeId, nodeName: nodeId === 'gateway' ? 'Gateway' : 'Windows PC',
      locationLabel: nodeId === 'gateway' ? 'Gateway profile' : 'Remote profile', planType: null, error: null,
      quotas: [{ accountId: id, providerType, rateLimitType: 'five_hour', utilization: rounds[round][index], updatedAt, models: [], credits: null }],
    })
    return { generatedAt: updatedAt, profiles: [
      profile(0, 'codex', 'codex', 'Codex', 'Privat'),
      profile(1, 'claude', 'claude-code', 'Claude Code', 'Work'),
      profile(2, 'go', 'opencode-go', 'OpenCode Go', 'Go'),
      profile(3, 'codex-pc', 'codex', 'Codex', 'PC', 'windows'),
    ] }
  }
  const held: Array<() => Promise<void>> = []
  let forced = 0
  await page.route('**/api/provider-usage/summary*', route => {
    if (new URL(route.request().url()).searchParams.get('refresh') !== 'force') return route.fulfill({ json: summary(0) })
    const round = ++forced
    held.push(() => route.fulfill({ json: summary(round) }))
  })
  await page.goto('/src/e2e-fixtures/index.html')
  await page.evaluate(() => import('/src/e2e-fixtures/usage-prefetch.tsx'))
  await page.getByRole('button', { name: 'Show usage' }).click()
  const dialog = page.getByRole('dialog')
  await expect(dialog.getByText('20% used', { exact: true })).toBeVisible()
  await expect(dialog.getByTestId('usage-profile-spinner')).toHaveCount(0)

  const refresh = dialog.getByRole('button', { name: 'Refresh', exact: true })
  await refresh.click()
  await expect(dialog.getByRole('button', { name: 'Refreshing…' })).toBeDisabled()
  // Every profile on the device reloads together, each with its own spinner.
  await expect(dialog.getByTestId('usage-profile-spinner')).toHaveCount(3)
  await expect(dialog.getByText('Refreshing all providers…', { exact: true })).toBeVisible()
  expect(forced).toBe(1)
  await dialog.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/usage-refresh-spinners.png'), animations: 'disabled' })

  await held.shift()!()
  await expect(dialog.getByText('45% used', { exact: true })).toBeVisible()
  await expect(dialog.getByTestId('usage-profile-spinner')).toHaveCount(0)
  await expect(dialog.getByRole('button', { name: 'Claude Code Work 60%' })).toBeVisible()
  await dialog.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/usage-refresh-done.png'), animations: 'disabled' })

  // A second press asks for another live refresh instead of replaying the last answer.
  await refresh.click()
  await expect.poll(() => forced).toBe(2)
  await expect(dialog.getByTestId('usage-profile-spinner')).toHaveCount(3)
  await held.shift()!()
  await expect(dialog.getByText('50% used', { exact: true })).toBeVisible()
  await expect(refresh).toBeEnabled()
})
