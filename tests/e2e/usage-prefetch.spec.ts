import path from 'node:path'
import { expect, test } from '@playwright/test'

for (const saved of [true, false]) {
  test(`Codex connection failure with saved usage = ${saved} clears after refresh`, async ({ page }) => {
    await page.setViewportSize({ width: saved ? 1280 : 390, height: 844 })
    await page.route('**/api/provider-usage/summary*', route => {
      const mode = new URL(route.request().url()).searchParams.get('refresh')
      const recovered = mode === 'force'
      return route.fulfill({ json: { generatedAt: new Date().toISOString(), profiles: [{
        id: 'codex', providerType: 'codex', providerLabel: 'Codex', profileLabel: 'Personal',
        locationLabel: 'Gateway profile', planType: 'plus',
        error: mode === '1' ? 'failed to fetch codex rate limits: error sending request for url (https://chatgpt.com/backend-api/wham/usage)' : null,
        quotas: saved || recovered ? [{
          accountId: 'codex', providerType: 'codex', rateLimitType: 'five_hour',
          utilization: recovered ? 0.53 : 0.42, updatedAt: new Date(Date.now() - (recovered ? 0 : 900000)).toISOString(),
          resetsAt: new Date(Date.now() + 7200000).toISOString(), models: [], credits: null,
        }] : [],
      }] } })
    })
    await page.goto('/src/e2e-fixtures/index.html')
    await page.evaluate(() => import('/src/e2e-fixtures/usage-prefetch.tsx'))
    await page.getByRole('button', { name: 'Show usage' }).click()
    const dialog = page.getByRole('dialog')
    await expect(dialog.getByText(saved ? /Showing the last reported usage/ : /Try refreshing in a moment/)).toBeVisible()
    await expect(dialog).not.toContainText('wham/usage')
    if (saved) {
      await expect(dialog.getByText('42% used')).toBeVisible()
      await dialog.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/codex-usage-offline.png'), animations: 'disabled' })
    }
    await dialog.getByRole('button', { name: 'Refresh', exact: true }).click()
    await expect(dialog.getByText('53% used')).toBeVisible()
    await expect(dialog).not.toContainText('Couldn’t reach Codex')
  })
}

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
  await page.setViewportSize({ width: 390, height: 844 })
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

test('Refresh starts every supported profile and updates each as it finishes', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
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
  const held = new Map<string, () => Promise<void>>()
  const roundsByProfile = new Map<string, number>()
  await page.route('**/api/provider-usage/summary*', route => {
    const query = new URL(route.request().url()).searchParams
    if (query.get('refresh') !== 'force') return route.fulfill({ json: summary(0) })
    const id = query.get('profileId')!
    const round = (roundsByProfile.get(id) ?? 0) + 1
    roundsByProfile.set(id, round)
    const data = summary(round)
    held.set(id, () => round === 2 && id === 'go'
      ? route.fulfill({ status: 503 })
      : route.fulfill({ json: { ...data, profiles: data.profiles.filter(profile => profile.id === id) } }))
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
  await expect(dialog.getByTestId('usage-profile-spinner')).toHaveCount(3)
  await expect(dialog.getByText('Refreshing providers…', { exact: true })).toBeVisible()
  await expect.poll(() => [...held.keys()].sort()).toEqual(['claude', 'codex', 'go'])
  await held.get('codex')!()
  await expect(dialog.getByText('45% used', { exact: true })).toBeVisible()
  await expect(dialog.getByRole('heading', { name: 'Privat', exact: true }).locator('svg')).toHaveCount(0)
  await expect(dialog.getByTestId('usage-profile-spinner')).toHaveCount(2)
  await dialog.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/usage-refresh-progress.png'), animations: 'disabled' })
  await Promise.all([held.get('claude')!(), held.get('go')!()])
  await expect(dialog.getByTestId('usage-profile-spinner')).toHaveCount(0)
  await expect(dialog.getByRole('button', { name: 'Claude Code Work 60%' })).toBeVisible()
  await dialog.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/usage-refresh-done.png'), animations: 'disabled' })

  // A second press asks for another live refresh instead of replaying the last answer.
  await refresh.click()
  await expect.poll(() => [...roundsByProfile.values()]).toEqual([2, 2, 2])
  await expect(dialog.getByTestId('usage-profile-spinner')).toHaveCount(3)
  await Promise.all([...held.values()].map(release => release()))
  await expect(dialog.getByText('50% used', { exact: true })).toBeVisible()
  await expect(refresh).toBeEnabled()
  await dialog.getByRole('button', { name: /OpenCode Go Go 15% Refresh issue/ }).click()
  await expect(dialog.getByText('Refresh issue: Usage request failed (503)')).toBeVisible()
  await page.setViewportSize({ width: 320, height: 720 })
  await expect.poll(() => dialog.evaluate(element => element.scrollWidth <= element.clientWidth)).toBe(true)
})
