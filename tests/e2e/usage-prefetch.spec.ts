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

test('provider warnings clear independently and failed retries keep the latest saved usage', async ({ page }) => {
  await page.setViewportSize({ width: 1200, height: 900 })
  await page.emulateMedia({ colorScheme: 'dark' })
  const providers = [
    ['claude-code', 'Claude Code', 'Personal', 'five_hour', 100, 18],
    ['mistral-vibe', 'Mistral Vibe', 'Personal', 'monthly', 25, 28],
    ['muse-code', 'Muse Code', 'Personal', 'window', 62, 33],
    ['ollama', 'Ollama', 'Local', 'monthly', 90, 45],
    ['ollama', 'Ollama', 'Office', 'seven_day', 100, 71],
  ] as const
  const started = Date.now()
  let phase = 0
  const error = 'Usage is temporarily unavailable.'
  await page.route('**/api/provider-usage/summary*', route => {
    const query = new URL(route.request().url()).searchParams
    const force = query.get('refresh') === 'force'
    const selected = query.get('profileId')
    if (force && phase === 1 && selected === 'profile-4') return route.fulfill({ status: 503 })
    const profiles = providers.map(([providerType, providerLabel, profileLabel, rateLimitType, saved, live], index) => {
      const id = `profile-${index}`
      const percent = force ? live : phase && index === 4 ? 93 : saved
      return {
        id, providerType, providerLabel, profileLabel, nodeId: 'gateway',
        locationLabel: providerType === 'ollama' ? 'Jait backend' : 'Gateway profile',
        error: query.get('refresh') === '1' ? error : null,
        quotas: [{
          accountId: id, providerType, rateLimitType, utilization: percent / 100,
          status: percent === 100 ? 'rejected' : 'allowed', models: [], credits: null,
          updatedAt: new Date(started - (2 - phase) * 60_000).toISOString(),
          resetsAt: new Date(started + 10_800_000).toISOString(), resetSource: 'provider-reported',
        }],
      }
    })
    return route.fulfill({ json: {
      generatedAt: new Date().toISOString(),
      profiles: force ? profiles.filter(profile => profile.id === selected) : profiles,
    } })
  })
  await page.goto('/src/e2e-fixtures/index.html')
  await page.evaluate(() => document.documentElement.classList.add('dark'))
  await page.evaluate(() => import('/src/e2e-fixtures/usage-prefetch.tsx'))
  await page.getByRole('button', { name: 'Show usage' }).click()
  const dialog = page.getByRole('dialog')
  const warnings = dialog.getByRole('button', { name: /Refresh issue/ })
  await expect(warnings).toHaveCount(5)
  await warnings.first().getByText('Refresh issue', { exact: true }).locator('..').hover()
  await expect(page.getByRole('tooltip')).toContainText(error)
  const refresh = dialog.getByRole('button', { name: 'Refresh', exact: true })
  phase = 1
  await refresh.click()
  await expect(warnings).toHaveCount(1)
  await expect(warnings).toHaveAccessibleName('Ollama Office 93% Refresh issue')
  await warnings.click()
  await expect(dialog.getByText('93% used')).toBeVisible()
  await expect(dialog.getByText(/Usage request failed/)).toBeVisible()
  phase = 2
  await refresh.click()
  await expect(dialog.getByText('71% used')).toBeVisible()
  await expect(warnings).toHaveCount(0)
  for (const [, provider, profile, , , percent] of providers) {
    await expect(dialog.getByRole('button', { name: `${provider} ${profile} ${percent}%` })).toBeVisible()
  }
  await expect(dialog.getByText(/Usage request failed/)).toHaveCount(0)
  await expect(dialog.getByTestId('usage-profile-spinner')).toHaveCount(0)
  await dialog.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/usage-provider-recovery.png'), animations: 'disabled' })
})

test('Refresh starts every supported profile and updates each as it finishes', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  const rounds = [[0.2, 0.3, 0.1, 0.4], [0.45, 0.6, 0.15, 0.5], [0.5, 0.65, 0.2, 0.55]]
  const startedAt = Date.now()
  const summary = (round: number) => {
    const updatedAt = new Date(startedAt - (2 - round) * 60_000).toISOString()
    const profile = (index: number, id: string, providerType: string, providerLabel: string, profileLabel: string, nodeId = 'gateway') => ({
      id, providerType, providerLabel, profileLabel, nodeId, nodeName: nodeId === 'gateway' ? 'Gateway' : 'Windows PC',
      locationLabel: nodeId === 'gateway' ? 'Gateway profile' : 'Remote profile', planType: null, error: null,
      quotas: [{
        accountId: id, providerType, rateLimitType: 'five_hour', utilization: rounds[round][index], updatedAt,
        resetsAt: id === 'codex' ? new Date(Date.now() + (round === 0 ? -1 : 1) * 3_600_000).toISOString() : null,
        models: [], credits: null,
      }],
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
  await expect(dialog.getByText(/Reset time passed/)).toBeVisible()
  await expect(dialog.getByTestId('usage-profile-spinner')).toHaveCount(0)

  const refresh = dialog.getByRole('button', { name: 'Refresh', exact: true })
  await refresh.click()
  await expect(dialog.getByRole('button', { name: 'Refreshing…' })).toBeDisabled()
  await expect(dialog.getByTestId('usage-profile-spinner')).toHaveCount(3)
  await expect(dialog.getByText('Refreshing providers…', { exact: true })).toBeVisible()
  await expect.poll(() => [...held.keys()].sort()).toEqual(['claude', 'codex', 'go'])
  await held.get('codex')!()
  await expect(dialog.getByText('45% used', { exact: true })).toBeVisible()
  await expect(dialog.getByText(/Resets in/)).toBeVisible()
  await expect(dialog.getByText(/Reset time passed/)).toHaveCount(0)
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

test('Usage modal Chat usage tab shows range presets, custom datetimes, filters, and refreshes', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 })
  let chatUsageRequests = 0
  await page.route('**/api/provider-usage/summary*', route => route.fulfill({ json: {
    generatedAt: new Date().toISOString(),
    profiles: [{
      id: 'mistral-vibe-01a289a3-e2c3-718e-9353-dd73cc0d6f85',
      providerType: 'mistral-vibe',
      providerLabel: 'Mistral Vibe',
      profileLabel: 'Personal',
      locationLabel: 'Gateway profile',
      error: null,
      quotas: [],
    }],
  } }))
  await page.route('**/api/chat/usage*', route => {
    chatUsageRequests += 1
    const url = new URL(route.request().url())
    const period = url.searchParams.get('period')
    const monthly = period === 'year'
    const until = new Date(url.searchParams.get('end') || new Date().toISOString())
    const length = monthly ? 12 : period === 'week' ? 7 : period === 'quarter' ? 90 : 30
    return route.fulfill({ json: {
      buckets: Array.from({ length }, (_, index) => ({
        date: new Date(
          monthly
            ? Date.UTC(until.getUTCFullYear(), until.getUTCMonth() - 11 + index, 1)
            : until.getTime() - (length - 1 - index) * 86_400_000,
        ).toISOString().slice(0, 10),
        reportedTokens: monthly && index < 3 ? 0 : (1 + index % 5) * (monthly ? 720_000 : 116_000),
        estimatedTokens: monthly && index < 3 ? 0 : (index * 7 % 13) * (monthly ? 180_000 : 27_000),
      })),
      providers: ['OpenAI', 'Anthropic', 'codex-7cb9d720-d5d4-4c81-b38d-8a38315decac', 'mistral-vibe-01a289a3-e2c3-718e-9353-dd73cc0d6f85'],
      models: url.searchParams.get('provider') === 'OpenAI' ? ['GPT-5'] : ['GPT-5', 'Claude'],
      refreshedAt: new Date().toISOString(),
      trackedReplies: monthly ? 1881 : 380,
      costs: monthly ? [{ currency: 'USD', amount: 27.1, replies: 65 }] : [],
    } })
  })

  await page.goto('/src/e2e-fixtures/index.html')
  await page.evaluate(() => document.documentElement.classList.add('dark'))
  await page.evaluate(() => import('/src/e2e-fixtures/usage-prefetch.tsx'))
  await page.getByRole('button', { name: 'Show usage' }).click()

  const dialog = page.getByRole('dialog')
  const providersTab = dialog.getByRole('tab', { name: 'Provider limits' })
  const chatTab = dialog.getByRole('tab', { name: 'Chat usage' })
  await expect(providersTab).toHaveAttribute('aria-selected', 'true')
  await expect(dialog.getByRole('button', { name: /Mistral Vibe Personal/ })).toBeVisible()
  expect(chatUsageRequests).toBe(0)

  const initial = page.waitForRequest(req => req.url().includes('/api/chat/usage?'))
  await chatTab.click()
  expect(Object.fromEntries(new URL((await initial).url()).searchParams)).toEqual({ period: 'month' })
  await expect(chatTab).toHaveAttribute('aria-selected', 'true')
  await expect(dialog.getByText('No cost estimates recorded for this period.')).toBeVisible()

  const timeSpan = dialog.getByRole('combobox', { name: 'Time span' })
  const chooseSpan = async (label: string) => {
    await timeSpan.click()
    await page.getByRole('option', { name: label }).click()
    await expect(timeSpan).toHaveText(label)
  }
  await expect(timeSpan).toHaveText('30 days')
  await chooseSpan('12 months')
  await expect(dialog.getByText('estimated cost', { exact: false })).toBeVisible()
  const chart = dialog.locator('[data-slot="chart"]')
  const plot = chart.getByRole('application', { name: 'Tokens by month, UTC' })
  await expect(chart.locator('.recharts-bar-rectangle path').first()).toBeVisible()
  await plot.focus()
  await expect(plot).toBeFocused()
  await page.keyboard.press('ArrowRight')
  const detail = chart.getByRole('status')
  await expect(detail).toContainText('Estimated')
  const firstPoint = await detail.innerText()
  await page.keyboard.press('ArrowRight')
  await expect(detail).not.toHaveText(firstPoint)
  await chart.locator('.recharts-bar-rectangle path').last().hover()
  await expect(detail).toContainText('1,440,000')
  await expect(detail).toContainText('2,160,000')
  await dialog.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/usage-modal-chat-usage-desktop.png'), animations: 'disabled' })

  await dialog.getByText('Token counts', { exact: true }).click()
  await expect(dialog.getByRole('row')).toHaveCount(13)
  await dialog.getByText('Token counts', { exact: true }).click()

  await chooseSpan('30 days')
  await expect(dialog.getByText('No cost estimates recorded for this period.')).toBeVisible()
  await chooseSpan('7 days')
  await dialog.getByText('Token counts', { exact: true }).click()
  await expect(dialog.getByRole('row')).toHaveCount(8)
  await dialog.getByRole('combobox', { name: 'Provider' }).click()
  const openAi = page.getByRole('option', { name: 'OpenAI' })
  await expect(openAi.locator('svg')).toBeVisible()
  await expect(page.getByRole('option', { name: 'Anthropic' }).locator('svg')).toBeVisible()
  await expect(page.getByRole('option', { name: 'Codex' }).locator('svg')).toBeVisible()
  await expect(page.getByRole('option', { name: /Mistral Vibe/ }).locator('svg')).toBeVisible()
  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/chat-usage-provider-menu.png'), animations: 'disabled' })
  await openAi.click()
  const providerFilter = dialog.getByRole('combobox', { name: 'Provider' })
  await expect(providerFilter.getByText('OpenAI', { exact: true }).and(providerFilter.locator('span'))).toBeVisible()
  await expect(providerFilter.locator('span[aria-hidden] svg')).toBeVisible()
  await dialog.getByRole('combobox', { name: 'Model' }).click()
  await expect(page.getByRole('option', { name: 'Claude' })).toHaveCount(0)
  await page.getByRole('option', { name: 'GPT-5' }).click()
  const rangeTrigger = dialog.getByRole('button', { name: 'Date range (UTC)' })
  await rangeTrigger.click()
  await expect(page.locator('.rdp-root')).toBeVisible()
  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/chat-usage-range-picker.png'), animations: 'disabled' })
  await page.getByLabel('From (UTC)', { exact: true }).fill('2025-11-01T00:00')
  await page.getByLabel('To (UTC)', { exact: true }).fill('2025-11-07T23:59')
  const request = page.waitForRequest(req => req.url().includes('/api/chat/usage?') && req.url().includes('start='))
  await page.getByRole('button', { name: 'Apply range' }).click()
  expect(Object.fromEntries(new URL((await request).url()).searchParams)).toEqual({
    period: 'week',
    provider: 'OpenAI',
    model: 'GPT-5',
    start: '2025-11-01T00:00:00.000Z',
    end: '2025-11-07T23:59:00.000Z',
  })
  await expect(timeSpan).toHaveText('Custom range')

  await chooseSpan('90 days')
  await dialog.getByText('Token counts', { exact: true }).click()
  await expect(dialog.getByRole('row')).toHaveCount(91)
  await dialog.getByRole('button', { name: 'Reset filters' }).click()
  await expect(timeSpan).toHaveText('30 days')
  await expect(dialog.getByText('All providers').first()).toBeVisible()
  await expect(dialog.getByText('All models').first()).toBeVisible()

  const beforeRefresh = chatUsageRequests
  await dialog.getByRole('button', { name: 'Refresh', exact: true }).click()
  await expect.poll(() => chatUsageRequests).toBe(beforeRefresh + 1)

  const allTimeRequest = page.waitForRequest(req => {
    const url = new URL(req.url())
    return url.pathname === '/api/chat/usage' && url.searchParams.get('all') === '1'
  })
  await chooseSpan('All time')
  expect(Object.fromEntries(new URL((await allTimeRequest).url()).searchParams)).toEqual({ period: 'year', all: '1' })
  await expect(rangeTrigger).toHaveText('All time')
  await dialog.getByRole('button', { name: 'Reset filters' }).click()
  await expect(timeSpan).toHaveText('30 days')

  await page.emulateMedia({ reducedMotion: 'reduce' })
  await expect(chart.locator('.recharts-bar-rectangle path').first()).toHaveCSS('animation-name', 'none')
  await page.setViewportSize({ width: 390, height: 844 })
  await expect(chart).toBeInViewport({ ratio: 1 })
  const axis = chart.locator('.recharts-cartesian-axis-tick-value').first()
  const checkAxisColor = async () => {
    const replies = dialog.getByText('380 tracked replies')
    await expect.poll(async () => {
      const muted = await replies.evaluate(el => getComputedStyle(el).color)
      return await axis.evaluate(el => getComputedStyle(el).fill) === muted
    }).toBe(true)
  }
  await checkAxisColor()
  await dialog.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/chat-usage-dark.png'), animations: 'disabled' })
  await page.evaluate(() => document.documentElement.classList.remove('dark'))
  await checkAxisColor()
  for (const width of [390, 320]) {
    await page.setViewportSize({ width, height: 844 })
    await expect.poll(() => dialog.evaluate(element => element.scrollWidth <= element.clientWidth)).toBe(true)
    await expect.poll(() => chart.evaluate(container => {
      const bounds = container.getBoundingClientRect()
      const dates = container.querySelectorAll('.recharts-xAxis-tick-labels .recharts-cartesian-axis-tick-value')
      return dates.length >= 3 && Array.from(dates).every(date => {
        const { left, right } = date.getBoundingClientRect()
        return left >= bounds.left - 1 && right <= bounds.right + 1
      })
    })).toBe(true)
  }
  await page.setViewportSize({ width: 390, height: 844 })
  await dialog.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/usage-modal-chat-usage-mobile.png'), animations: 'disabled' })
  for (const width of [390, 320]) {
    await page.setViewportSize({ width, height: 844 })
    await rangeTrigger.click()
    await expect(page.locator('.rdp-root')).toBeVisible()
    await expect.poll(() => page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true)
    if (width === 390) {
      await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/chat-usage-range-picker-mobile.png'), animations: 'disabled' })
    }
    await page.getByRole('button', { name: 'Cancel', exact: true }).click()
  }
})


test('shows OpenRouter key spend and the account balance status together', async ({ page }) => {
  await page.setViewportSize({ width: 900, height: 760 })
  await page.route('**/api/provider-usage/summary*', route => route.fulfill({ json: {
    generatedAt: new Date().toISOString(),
    profiles: [{
      id: 'openrouter', providerType: 'openrouter', providerLabel: 'OpenRouter', profileLabel: 'Personal',
      locationLabel: 'Jait backend', error: null, quotas: [],
      openRouterKeyUsage: { usage: 4.25, limitRemaining: 0 },
    }],
  } }))
  await page.goto('/src/e2e-fixtures/index.html')
  await page.evaluate(() => import('/src/e2e-fixtures/usage-prefetch.tsx'))
  await page.getByRole('button', { name: 'Show usage' }).click()
  const dialog = page.getByRole('dialog')
  await expect(dialog.getByText('API key spend')).toBeVisible()
  await expect(dialog.getByText('$4.25', { exact: true })).toBeVisible()
  await expect(dialog.getByText('$0.00', { exact: true })).toBeVisible()
  await expect(dialog.getByText('Account balance unavailable. Auto skips paid OpenRouter models.')).toBeVisible()
  await dialog.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/openrouter-key-usage.png'), animations: 'disabled' })
})

test.describe('Chat usage on touch screens', () => {
  test.use({ hasTouch: true, viewport: { width: 390, height: 844 } })

  test('recovers after a failed request and keeps only matching data after a failed refresh', async ({ page }) => {
    let calls = 0
    let offline = false
    const model = 'long-model-name-without-a-short-display-label-v2026'
    await page.route('**/api/provider-usage/summary*', route => route.fulfill({ json: {
      generatedAt: new Date().toISOString(), profiles: [],
    } }))
    await page.route('**/api/chat/usage*', route => {
      calls++
      if (offline || calls === 1) return route.fulfill({ status: 503 })
      const empty = new URL(route.request().url()).searchParams.has('model')
      return route.fulfill({ json: {
        buckets: empty ? [] : [
          { date: '2026-01-01', reportedTokens: 1100, estimatedTokens: 200 },
          { date: '2026-01-02', reportedTokens: 2800, estimatedTokens: 400 },
        ],
        providers: ['OpenAI'], models: [model], costs: [],
        refreshedAt: new Date().toISOString(), trackedReplies: empty ? 0 : 2,
      } })
    })
    await page.goto('/src/e2e-fixtures/index.html')
    await page.evaluate(() => document.documentElement.classList.add('dark'))
    await page.evaluate(() => import('/src/e2e-fixtures/usage-prefetch.tsx'))
    await page.getByRole('button', { name: 'Show usage' }).tap()
    const dialog = page.getByRole('dialog')
    await dialog.getByRole('tab', { name: 'Chat usage' }).tap()
    await expect(dialog.getByText('Loading chat usage…')).toBeVisible()
    const chart = dialog.locator('[data-slot="chart"]')
    await expect(chart).toBeVisible()
    expect(calls).toBe(2)
    await chart.locator('.recharts-bar-rectangle path').last().tap()
    await expect(chart.getByRole('status')).toContainText('2,800')
    await expect(chart.getByRole('status')).toContainText('400')
    offline = true
    await dialog.getByRole('button', { name: 'Refresh' }).tap()
    await expect(dialog.getByRole('alert')).toContainText('Showing the last available totals')
    await expect(chart).toBeVisible()
    await expect(dialog.getByRole('heading', { name: '4,500 tokens' })).toBeVisible()
    await dialog.getByRole('combobox', { name: 'Time span' }).tap()
    await page.getByRole('option', { name: '7 days' }).tap()
    await expect(chart).toHaveCount(0)
    await expect(dialog.getByRole('alert')).toContainText('Couldn’t load chat usage')
    offline = false
    await dialog.getByRole('button', { name: 'Retry' }).tap()
    await expect(chart).toBeVisible()
    await page.setViewportSize({ width: 320, height: 740 })
    await dialog.getByRole('combobox', { name: 'Model' }).tap()
    await page.getByRole('option', { name: model }).tap()
    await expect(dialog.getByText(/No tokens recorded/)).toBeVisible()
    await expect(chart).toHaveCount(0)
    await dialog.getByRole('button', { name: 'Reset filters' }).tap()
    await expect(chart).toBeVisible()
    const panel = dialog.getByRole('tabpanel')
    await expect.poll(() => panel.evaluate(el => el.scrollWidth <= el.clientWidth)).toBe(true)
    await page.evaluate(() => { document.documentElement.style.fontSize = '200%' })
    await expect.poll(() => panel.evaluate(el => el.scrollWidth <= el.clientWidth)).toBe(true)
  })
})
