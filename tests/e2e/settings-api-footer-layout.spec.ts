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
