import { expect, test, type Page } from '@playwright/test'
import path from 'node:path'

async function mockEmptySettingsApis(page: Page) {
  await page.route('**/api/**', async (route) => {
    const pathname = new URL(route.request().url()).pathname
    if (pathname.endsWith('/api/auth/me')) {
      return route.fulfill({ json: { authenticated: true, id: 'u1', username: 'tester', user: { id: 'u1', username: 'tester', role: 'admin' } } })
    }
    if (pathname.endsWith('/api/provider-accounts')) {
      return route.fulfill({ json: { accounts: [], providerTypes: [] } })
    }
    if (pathname.endsWith('/api/providers')) {
      return route.fulfill({ json: { providers: [], remoteProviders: [] } })
    }
    return route.fulfill({ json: {
      env_set: {}, sources: {}, effective: {}, nodes: [], devices: [], policies: [],
      accounts: [], providerTypes: [], providers: [], remoteProviders: [],
    } })
  })
}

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
  let chatUsageRequests = 0
  await page.route('**/api/**', route => {
    const url = new URL(route.request().url())
    if (url.pathname === '/api/chat/usage') {
      chatUsageRequests += 1
    }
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
  await expect(page.getByRole('heading', { name: 'Chat usage' })).toHaveCount(0)
  expect(chatUsageRequests).toBe(0)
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

test('API inputs ignore password managers and a new backend is revealed and focused', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 500 })
  await mockEmptySettingsApis(page)
  await page.goto('/src/e2e-fixtures/index.html')
  await page.evaluate(() => import('/src/e2e-fixtures/settings-api-footer-layout.tsx'))

  const search = page.getByRole('searchbox', { name: 'Search settings' })
  await expect(search).toHaveAttribute('autocomplete', 'off')
  await expect(search).toHaveAttribute('data-bwignore', 'true')
  await expect(search).toHaveAttribute('data-1p-ignore', 'true')
  await expect(search).toHaveAttribute('data-lpignore', 'true')

  await page.getByRole('button', { name: 'Add backend', exact: true }).click()
  const rows = page.locator('[data-backend-instance-id]')
  await expect(rows).toHaveCount(2)
  const newRow = rows.nth(1)
  await expect(newRow.getByRole('combobox', { name: 'Backend type', exact: true })).toBeFocused()
  await expect.poll(() => newRow.evaluate((element) => {
    const rect = element.getBoundingClientRect()
    return rect.top >= 0 && rect.bottom <= window.innerHeight
  })).toBe(true)
  await expect(newRow.getByLabel('Backend base URL', { exact: true })).toHaveAttribute('data-bwignore', 'true')
  await expect(newRow.getByLabel('Backend API key', { exact: true })).toHaveAttribute('autocomplete', 'off')
})

test('a newly created provider account is scrolled into view and focused', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 450 })
  const existing = Array.from({ length: 8 }, (_, index) => ({
    id: `existing-${index}`, providerType: 'codex', nodeId: 'gateway', label: `Existing ${index}`,
    userId: 'u1', createdAt: '', updatedAt: '',
  }))
  const createdAccount = {
    id: 'new-account', providerType: 'codex', nodeId: 'gateway', label: 'New work',
    userId: 'u1', createdAt: '', updatedAt: '',
  }
  let created = false
  await page.route('**/api/**', async (route) => {
    const request = route.request()
    const pathname = new URL(request.url()).pathname
    if (pathname.endsWith('/api/provider-accounts') && request.method() === 'POST') {
      created = true
      return route.fulfill({ status: 201, json: { account: createdAccount } })
    }
    if (pathname.endsWith('/api/provider-accounts')) {
      return route.fulfill({ json: {
        accounts: created ? [...existing, createdAccount] : existing,
        providerTypes: [{ providerType: 'codex', name: 'Codex', description: 'Coding agent' }],
      } })
    }
    if (pathname.endsWith('/api/providers')) {
      return route.fulfill({ json: { providers: [], remoteProviders: [] } })
    }
    if (pathname.endsWith('/api/auth/me')) {
      return route.fulfill({ json: { authenticated: true, id: 'u1', username: 'tester', user: { id: 'u1', username: 'tester', role: 'admin' } } })
    }
    return route.fulfill({ json: { env_set: {}, sources: {}, effective: {}, nodes: [], devices: [], policies: [], accounts: [], providers: [], remoteProviders: [] } })
  })
  await page.goto('/src/e2e-fixtures/index.html')
  await page.evaluate(() => import('/src/e2e-fixtures/settings-api-footer-layout.tsx'))

  const add = page.getByRole('button', { name: 'Add account', exact: true })
  await expect(page.getByRole('combobox', { name: 'Provider account type' })).toHaveText('Codex')
  await page.getByRole('textbox', { name: 'Account label' }).fill('New work')
  await expect(add).toBeEnabled()
  await add.click()

  const row = page.locator('[data-provider-account-id="new-account"]')
  await expect(row).toBeVisible()
  await expect(row).toBeFocused()
  await expect.poll(() => row.evaluate((element) => {
    const rect = element.getBoundingClientRect()
    return rect.top >= 0 && rect.bottom <= window.innerHeight
  })).toBe(true)
  await expect(page.getByRole('status').filter({ hasText: 'created on Gateway' })).toBeVisible()
})

test('save failures stay visible in filtered API views and preserve the draft', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 600 })
  await mockEmptySettingsApis(page)
  await page.goto('/src/e2e-fixtures/index.html?failSave=1')
  await page.evaluate(() => import('/src/e2e-fixtures/settings-api-footer-layout.tsx'))

  await page.getByRole('searchbox', { name: 'Search settings' }).fill('backend')
  const name = page.getByLabel('Backend instance name', { exact: true })
  await name.fill('Changed backend')
  const save = page.getByRole('button', { name: 'Save API settings', exact: true })
  await expect(save).toBeVisible()
  await save.click()

  const alert = page.getByRole('alert').filter({ hasText: 'database is locked' })
  await expect(alert).toBeVisible()
  await expect(alert).toContainText('Could not save API settings')
  await expect(alert).toContainText('Your edits are preserved')
  await expect(name).toHaveValue('Changed backend')
})

test('Tauri settings search moves into the desktop titlebar without a second header row', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 700 })
  await mockEmptySettingsApis(page)
  await page.goto('/src/e2e-fixtures/index.html?desktopHeader=1')
  await page.evaluate(() => import('/src/e2e-fixtures/settings-api-footer-layout.tsx'))

  const titlebar = page.locator('[data-desktop-titlebar]')
  const search = titlebar.getByRole('searchbox', { name: 'Search settings' })
  await expect(search).toBeVisible()
  await expect(page.locator('[data-settings-desktop-header]')).toHaveCount(1)
  await expect(page.locator('[data-settings-local-header]')).toHaveCount(0)
  await search.fill('providers')
  await expect(search).toHaveValue('providers')
  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/settings-desktop-header.png') })
})
