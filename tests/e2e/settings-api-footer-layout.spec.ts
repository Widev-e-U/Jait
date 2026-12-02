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
