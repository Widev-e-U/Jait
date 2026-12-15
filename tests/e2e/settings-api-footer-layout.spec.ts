import { expect, test } from '@playwright/test'
import path from 'node:path'

for (const collapsed of [false, true]) {
  test(`API settings save footer stays outside the ${collapsed ? 'collapsed' : 'expanded'} sidebar`, async ({ page }) => {
    await page.setViewportSize({ width: 1280, height: 800 })
    await page.route('**/api/**', async (route) => {
      const p = new URL(route.request().url()).pathname
      if (p.endsWith('/api/auth/me')) {
        return route.fulfill({ json: { authenticated: true, id: 'u1', username: 'tester', user: { id: 'u1', username: 'tester', role: 'admin' } } })
      }
      if (p.endsWith('/api/meeting-recordings/settings')) {
        return route.fulfill({ json: { configured: false, hasObsidianToken: false } })
      }
      return route.fulfill({
        json: {
          env_set: {},
          sources: {},
          effective: {},
          nodes: [],
          devices: [],
          policies: [],
          accounts: [],
          providerTypes: [],
          providers: [],
          remoteProviders: [],
        },
      })
    })

    await page.addInitScript((isCollapsed) => {
      localStorage.setItem('jait.navigationSidebarCollapsed', String(isCollapsed))
      localStorage.setItem('jait.settings.activeTab', 'api')
    }, collapsed)

    await page.goto('/src/e2e-fixtures/index.html')
    await page.evaluate(() => import('/src/e2e-fixtures/settings-api-footer-layout.tsx'))

    const sidebar = page.getByRole('complementary', { name: 'Workspace sidebar' })
    const saveButton = page.getByRole('button', { name: 'Save API settings', exact: true })
    await expect(sidebar).toBeVisible({ timeout: 8_000 })
    await expect(saveButton).toBeVisible({ timeout: 8_000 })

    const footer = saveButton.locator('xpath=ancestor::div[contains(@class, "border-t")][1]')
    await expect(footer).toBeVisible()

    const sidebarBox = await sidebar.boundingBox()
    const footerBox = await footer.boundingBox()
    expect(sidebarBox).not.toBeNull()
    expect(footerBox).not.toBeNull()

    // Footer must not overlap the left sidebar.
    expect(footerBox!.x).toBeGreaterThanOrEqual(sidebarBox!.x + sidebarBox!.width - 1)
    expect(footerBox!.y + footerBox!.height).toBeLessThanOrEqual(800 + 1)

    // Scroll down and verify footer stays anchored at bottom without overlapping the sidebar.
    await page.evaluate(() => {
      const scroller = document.querySelector('[data-settings-header]')?.closest('.overflow-y-auto')
      if (scroller) scroller.scrollTop = 450
    })

    const scrolledFooterBox = await footer.boundingBox()
    expect(scrolledFooterBox).not.toBeNull()
    expect(scrolledFooterBox!.x).toBeGreaterThanOrEqual(sidebarBox!.x + sidebarBox!.width - 1)
    expect(scrolledFooterBox!.y + scrolledFooterBox!.height).toBeLessThanOrEqual(800 + 1)

    await page.screenshot({
      path: path.resolve(__dirname, `../../.jait/shots/settings-api-footer-layout-${collapsed ? 'collapsed' : 'expanded'}.png`),
    })
  })
}

test('General settings shows daily and monthly chat usage', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 })
  await page.route('**/api/**', route => {
    const url = new URL(route.request().url())
    if (url.pathname === '/api/auth/me') {
      return route.fulfill({ json: { authenticated: true, id: 'u1', username: 'tester', user: { id: 'u1', username: 'tester', role: 'admin' } } })
    }
    if (url.pathname === '/api/chat/usage') {
      const period = url.searchParams.get('period')
      const monthly = period === 'year'
      const until = new Date(url.searchParams.get('end') || new Date().toISOString())
      const length = monthly ? 12 : period === 'week' ? 7 : period === 'quarter' ? 90 : 30
      return route.fulfill({ json: {
        buckets: Array.from({ length }, (_, index) => ({
          date: new Date(monthly ? Date.UTC(until.getUTCFullYear(), until.getUTCMonth() - 11 + index, 1) : until.getTime() - (length - 1 - index) * 86_400_000).toISOString().slice(0, 10),
          reportedTokens: monthly && index < 3 ? 0 : (1 + index % 5) * (monthly ? 720_000 : 116_000),
          estimatedTokens: monthly && index < 3 ? 0 : (index * 7 % 13) * (monthly ? 180_000 : 27_000),
        })),
        providers: ['OpenAI', 'Anthropic'],
        models: url.searchParams.get('provider') === 'OpenAI' ? ['GPT-5'] : ['GPT-5', 'Claude'],
        refreshedAt: new Date().toISOString(),
        trackedReplies: monthly ? 1881 : 380,
        costs: monthly ? [{ currency: 'USD', amount: 27.1, replies: 65 }] : [],
      } })
    }
    if (url.pathname === '/api/meeting-recordings/settings') {
      return route.fulfill({ json: { configured: false, hasObsidianToken: false } })
    }
    return route.fulfill({ json: { env_set: {}, sources: {}, effective: {}, nodes: [], devices: [], accounts: [], policies: [], providerTypes: [], providers: [], remoteProviders: [] } })
  })
  await page.goto('/src/e2e-fixtures/index.html')
  await page.evaluate(async () => {
    history.replaceState(null, '', '/settings?tab=general')
    await import('/src/e2e-fixtures/settings-api-footer-layout.tsx')
  })
  const title = page.getByRole('heading', { name: 'Chat usage' })
  await expect(title).toBeVisible()
  const updateTitle = page.getByRole('heading', { name: 'Software Update' })
  await expect(updateTitle).toBeVisible()
  await expect.poll(async () => (await updateTitle.boundingBox())!.y).toBeLessThan((await title.boundingBox())!.y)
  await expect(page.getByText('No cost estimates recorded for this period.')).toBeVisible()
  const month = page.getByRole('button', { name: '30 days' })
  const year = page.getByRole('button', { name: '12 months' })
  await expect(month).toHaveAttribute('aria-pressed', 'true')
  await year.focus()
  await page.keyboard.press('Enter')
  await expect(year).toHaveAttribute('aria-pressed', 'true')
  await expect(page.getByText('estimated cost', { exact: false })).toBeVisible()
  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/general-chat-usage-year.png') })
  await page.getByText('Show token counts').click()
  await expect(page.getByRole('row')).toHaveCount(13)
  await page.getByText('Show token counts').click()

  await month.click()
  await expect(page.getByText('No cost estimates recorded for this period.')).toBeVisible()
  const card = title.locator('../..')
  await card.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/chat-usage-filters.png') })
  await card.getByRole('button', { name: '7 days' }).click()
  await card.getByText('Show token counts').click()
  await expect(card.getByRole('row')).toHaveCount(8)
  await card.getByRole('combobox', { name: 'Provider' }).click()
  await page.getByRole('option', { name: 'OpenAI' }).click()
  await card.getByRole('combobox', { name: 'Model' }).click()
  await expect(page.getByRole('option', { name: 'Claude' })).toHaveCount(0)
  await page.getByRole('option', { name: 'GPT-5' }).click()
  const request = page.waitForRequest(req => req.url().includes('/api/chat/usage?') && req.url().includes('end='))
  await card.getByLabel('Through (UTC)').fill('2025-11-30')
  expect(Object.fromEntries(new URL((await request).url()).searchParams)).toEqual({
    period: 'week', provider: 'OpenAI', model: 'GPT-5', end: '2025-11-30',
  })
  await card.getByRole('button', { name: '90 days' }).click()
  await card.getByText('Show token counts').click()
  await expect(card.getByRole('row')).toHaveCount(91)
  await card.getByRole('button', { name: 'Reset filters' }).click()
  await expect(month).toHaveAttribute('aria-pressed', 'true')
  await expect(card.getByText('All providers').first()).toBeVisible()
  await expect(card.getByText('All models').first()).toBeVisible()
  const search = page.getByRole('searchbox', { name: 'Search settings' })
  await expect(search).toBeVisible()
  // The production shell omits the desktop sidebar on mobile.
  await page.addStyleTag({ content: '@media (max-width: 640px) { [aria-label="Workspace sidebar"] { display: none; } }' })
  await page.evaluate(() => document.documentElement.classList.remove('dark'))
  for (const width of [390, 320]) {
    await page.setViewportSize({ width, height: 800 })
    await expect.poll(() => card.evaluate(element => element.scrollWidth <= element.clientWidth)).toBe(true)
    const searchBox = await search.boundingBox()
    expect(searchBox!.x + searchBox!.width).toBeLessThanOrEqual(width)
  }
  await page.setViewportSize({ width: 390, height: 800 })
  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/general-chat-usage-month-mobile.png') })
})

test('provider account controls fit the available Settings pane', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 })
  await page.addInitScript(() => localStorage.setItem('jait.navigationSidebarCollapsed', 'false'))
  await page.route('**/api/**', route => {
    const pathname = new URL(route.request().url()).pathname
    if (pathname === '/api/auth/me') {
      return route.fulfill({ json: { authenticated: true, id: 'u1', username: 'tester', user: { id: 'u1', username: 'tester', role: 'admin' } } })
    }
    if (pathname === '/api/provider-accounts') {
      return route.fulfill({ json: {
        accounts: [],
        providerTypes: [{ providerType: 'codex', name: 'Codex', description: 'Coding agent' }],
      } })
    }
    return route.fulfill({ json: { env_set: {}, sources: {}, effective: {}, nodes: [], devices: [], accounts: [], policies: [], providers: [], remoteProviders: [] } })
  })
  await page.goto('/src/e2e-fixtures/index.html')
  await page.evaluate(() => import('/src/e2e-fixtures/settings-api-footer-layout.tsx'))
  // Match the production shell, which hides the desktop sidebar on phones.
  await page.addStyleTag({ content: '@media (max-width: 640px) { [aria-label="Workspace sidebar"] { display: none; } }' })

  const providerType = page.getByRole('combobox', { name: 'Provider account type' })
  const device = page.getByRole('combobox', { name: 'Provider account device' })
  const label = page.getByRole('textbox', { name: 'Account label' })
  const addAccount = page.getByRole('button', { name: 'Add account' })
  const form = page.getByRole('group', { name: 'Add provider account' })
  await expect(providerType).toHaveText('Codex')
  await expect(addAccount).toBeDisabled()
  await label.fill('Work')
  await page.keyboard.press('Tab')
  await expect(addAccount).toBeFocused()
  await expect(addAccount).toBeEnabled()

  for (const width of [1280, 810, 390, 320]) {
    await page.setViewportSize({ width, height: 900 })
    await expect.poll(() => form.evaluate(element => element.scrollWidth <= element.clientWidth), { message: `Provider account form fits at ${width}px` }).toBe(true)
    const providerBox = (await providerType.boundingBox())!
    const deviceBox = (await device.boundingBox())!
    const addBox = (await addAccount.boundingBox())!
    expect(addBox.x + addBox.width).toBeLessThanOrEqual(width)
    if (width <= 390) {
      expect(deviceBox.y).toBeGreaterThan(providerBox.y)
    } else {
      expect(deviceBox.y).toBe(providerBox.y)
    }
    if (width === 390) await page.evaluate(() => document.documentElement.classList.remove('dark'))
    if (width === 390 || width === 1280) {
      await form.locator('..').screenshot({ path: path.resolve(__dirname, `../../.jait/shots/settings-provider-accounts-${width}.png`) })
    }
  }
})

test('General settings exposes the global Docker agent sandbox toggle (off by default)', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 })
  await page.route('**/api/**', route => {
    const url = new URL(route.request().url())
    if (url.pathname === '/api/auth/me') {
      return route.fulfill({ json: { authenticated: true, id: 'u1', username: 'tester', user: { id: 'u1', username: 'tester', role: 'admin' } } })
    }
    if (url.pathname === '/api/meeting-recordings/settings') {
      return route.fulfill({ json: { configured: false, hasObsidianToken: false } })
    }
    return route.fulfill({ json: { env_set: {}, sources: {}, effective: {}, nodes: [], devices: [], accounts: [], policies: [], providerTypes: [], providers: [], remoteProviders: [], buckets: [], trackedReplies: 0, costs: [] } })
  })
  await page.goto('/src/e2e-fixtures/index.html')
  await page.evaluate(async () => {
    history.replaceState(null, '', '/settings?tab=general')
    await import('/src/e2e-fixtures/settings-api-footer-layout.tsx')
  })

  const heading = page.getByRole('heading', { name: 'Agent shell sandbox' })
  await heading.scrollIntoViewIfNeeded()
  await expect(heading).toBeVisible()
  const toggle = page.getByRole('switch', { name: 'Run agent shell commands in Docker sandbox by default' })
  await expect(toggle).toBeVisible()
  await expect(toggle).toHaveAttribute('aria-checked', 'false')

  await toggle.click()
  await expect(toggle).toHaveAttribute('aria-checked', 'true')
  await toggle.click()
  await expect(toggle).toHaveAttribute('aria-checked', 'false')

  await page.screenshot({
    path: path.resolve(__dirname, '../../.jait/shots/settings-general-agent-sandbox.png'),
  })
})
