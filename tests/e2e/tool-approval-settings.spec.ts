import { expect, test } from '@playwright/test'
import path from 'node:path'

const assist = 'homeassistant.assist'
const services = 'homeassistant.call_service'
const toolNames = [assist, services, 'homeassistant.states', 'homeassistant.services']
const tools = toolNames.map(name => ({ name }))
const approve = (toolName: string) => ({ toolName, approvedAt: '2026-12-14T11:00:00Z' })

test('Tools settings displays, adds, removes, and clears saved approvals', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 })
  let approvals = [approve(assist), approve(`outgoing:email_send:${'abcd0123'.repeat(8)}`)]
  let failedFirstLoad = false
  await page.routeWebSocket(/\/ws(?:[/?]|$)/, () => {})
  await page.route('**/api/**', route => {
    const pathname = new URL(route.request().url()).pathname
    if (pathname === '/api/auth/me') {
      return route.fulfill({ json: { authenticated: true, id: 'u1', username: 'tester', user: { id: 'u1', username: 'tester' } } })
    }
    if (pathname === '/api/auth/settings/tools') {
      return route.fulfill({ json: { tools: toolNames.map(name => ({
        name, tier: 'standard', category: 'network', source: 'builtin', enabled: true, locked: false, description: 'Home Assistant',
      })) } })
    }
    if (pathname.startsWith('/api/consent/tool-approvals')) {
      const method = route.request().method()
      if (method === 'GET' && !failedFirstLoad) {
        failedFirstLoad = true
        return route.fulfill({ status: 503, json: {} })
      }
      if (method === 'POST') {
        expect(route.request().postDataJSON()).toEqual({ toolName: services })
        approvals.push(approve(services))
      }
      if (method === 'DELETE') {
        approvals = pathname.endsWith('/tool-approvals') ? []
          : approvals.filter(approval => !decodeURIComponent(pathname).endsWith(`/tool-approvals/${approval.toolName}`))
      }
      return route.fulfill({ json: { approvals: approvals.toSorted((a, b) => a.toolName.localeCompare(b.toolName)), tools } })
    }
    return route.fulfill({ json: { env_set: {}, sources: {}, effective: {}, nodes: [], devices: [], accounts: [], providerTypes: [], providers: [], remoteProviders: [] } })
  })
  await page.goto('/src/e2e-fixtures/index.html')
  await page.evaluate(async () => {
    history.replaceState(null, '', '/settings?tab=tools')
    await import('/src/e2e-fixtures/settings-api-footer-layout.tsx')
  })

  const card = page.locator('#tool-approvals')
  await expect(card.getByText('Couldn’t load saved approvals.')).toBeVisible()
  await card.getByRole('button', { name: 'Retry' }).click()
  const table = page.getByRole('table', { name: 'Saved tool approvals' })
  await expect(table.getByText(assist)).toBeVisible()
  await expect(table.getByRole('row')).toHaveCount(3)

  await card.getByRole('button', { name: 'Add tool' }).click()
  const dialog = page.getByRole('dialog', { name: 'Approve a tool forever' })
  const search = dialog.getByRole('textbox', { name: 'Search tools' })
  await search.fill('invalid tool name')
  await expect(dialog.getByText('No tools match your search.')).toBeVisible()
  await search.fill('homeassistant')
  await dialog.getByRole('radio', { name: services }).check()
  await dialog.getByRole('button', { name: 'Approve forever' }).click()
  await expect(dialog).toHaveCount(0)
  await expect(table.getByText(services)).toBeVisible()
  await card.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/saved-tool-approvals.png'), animations: 'disabled' })

  // Match the narrow shell, which hides the desktop sidebar instead of shrinking the Settings pane.
  await page.addStyleTag({ content: '@media (max-width: 640px) { [aria-label="Workspace sidebar"] { display: none; } }' })
  for (const width of [390, 320]) {
    await page.setViewportSize({ width, height: 800 })
    await expect.poll(() => card.evaluate(element => element.scrollWidth <= element.clientWidth)).toBe(true)
  }
  await card.getByRole('button', { name: /Remove approval for email_send/ }).click()
  await expect(table.getByText(/One outgoing action/)).toHaveCount(0)
  await card.getByRole('button', { name: `Remove approval for ${assist}` }).click()
  await expect(table.getByText(assist)).toHaveCount(0)
  await card.getByRole('button', { name: 'Clear all', exact: true }).click()
  await page.getByRole('button', { name: 'Clear all', exact: true }).last().click()
  await expect(card.getByText('No tools are approved forever.')).toBeVisible()
})
