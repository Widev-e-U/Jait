import path from 'node:path'
import { expect, test, type Page } from '@playwright/test'

// The first Vite request may optimize dependencies on a fresh checkout.
test.setTimeout(120_000)

async function expectPickerLabelToFit(page: Page) {
  const label = page.getByRole('button', { name: 'Inspect resource' }).locator(':scope > span')
  await expect(label).toBeVisible()
  expect(await label.evaluate(el => el.scrollWidth <= el.clientWidth + 1)).toBe(true)
}

async function inspect(page: Page, name: string) {
  await page.getByRole('button', { name: 'Inspect resource' }).click()
  const input = page.getByRole('combobox', { name: 'Find a resource' })
  await expect(input).toBeFocused()
  await input.fill(name)
  await page.getByRole('option').filter({ hasText: name }).click()
  await expect(page.getByRole('complementary', { name: 'Node details' })).toBeVisible()
}

for (const width of [1280, 390, 320]) {
  test(`Docker resources have meaningful identity and expandable groups at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 850 })
    let unavailable = false
    const container = (name: string, category: string, icon: string) => ({
      id: `docker-${name}`, type: 'resource', kind: 'container', name,
      parentId: 'gateway', icon, category, online: true, status: 'running',
      source: 'Local Docker inventory', observedAt: '2026-10-15T10:00:00Z', addresses: ['172.17.0.2'],
      facts: [{ label: 'Image', value: category === 'sandbox' ? 'jait/sandbox:latest' : 'nginx:alpine' }, { label: 'Access', value: 'Metadata available' }],
    })
    await page.route('**/api/network/topology', route => route.fulfill({ json: {
      gateway: { id: 'gateway', type: 'gateway', name: 'movable-base', ip: '192.168.178.60', platform: 'linux', providers: [], online: true, version: '0.1.936' },
      devices: [], hosts: [], meshNodes: [], scannedAt: '2026-10-15T10:00:00Z',
      resources: unavailable ? [] : [container('sandbox-alpha', 'sandbox', 'jait'), container('sandbox-beta', 'sandbox', 'jait'), container('web-server', 'application', 'nginx')],
      inventory: { status: unavailable ? 'unavailable' : 'available', truncated: false },
    } }))
    await page.goto('/src/e2e-fixtures/network-resources.html')
    const panel = page.locator('#network-resource-fixture')
    await expect(panel.getByLabel('Visible graph nodes')).toHaveText('3 shown')
    const scan = panel.getByRole('button', { name: 'Rescan network', exact: true })
    await expect(scan).toBeVisible()
    await expectPickerLabelToFit(page)
    const scanBox = await scan.boundingBox()
    expect(scanBox!.x + scanBox!.width).toBeLessThanOrEqual(width)
    await inspect(page, 'Jait sandboxes')
    await expect(panel.getByText('Jait sandboxes · 2', { exact: true }).last()).toBeVisible()
    await expect(panel.getByLabel('Sandbox resources').getByRole('button')).toHaveCount(2)
    await panel.getByLabel('Find sandbox').fill('alpha')
    await expect(panel.getByLabel('Sandbox resources').getByRole('button')).toHaveCount(1)
    await panel.getByLabel('Sandbox resources').getByRole('button').click()
    await expect(panel.getByText('jait/sandbox:latest', { exact: true })).toBeVisible()
    await expect(panel.getByRole('img', { name: 'jait logo' })).toBeVisible()
    // A hidden group member stays selected across graph recomputation.
    await expect(panel.getByText('Metadata available', { exact: true })).toBeVisible()
    await inspect(page, 'web-server')
    await expect(panel.getByRole('img', { name: 'nginx logo' })).toBeVisible()
    await expect(panel.getByText('nginx:alpine', { exact: true })).toBeVisible()
    await page.screenshot({ animations: 'disabled', path: path.resolve(__dirname, '../../.jait/shots/', `network-resource-details-${width}.png`) })
    await panel.getByRole('button', { name: 'Close node details' }).click()
    await panel.getByRole('button', { name: 'Expand sandboxes', exact: true }).click()
    await expect(panel.getByLabel('Visible graph nodes')).toHaveText('5 shown')
    await panel.getByRole('button', { name: 'Collapse sandboxes', exact: true }).click()
    await expect(panel.getByLabel('Visible graph nodes')).toHaveText('3 shown')
    await page.screenshot({ animations: 'disabled', path: path.resolve(__dirname, '../../.jait/shots/', `network-resources-${width}.png`) })
    const refreshBounds = await panel.getByRole('button', { name: 'Refresh', exact: true }).boundingBox()
    expect(refreshBounds!.x + refreshBounds!.width).toBeLessThanOrEqual(width)
    if (width === 320) {
      // The sandbox shortcut uses one more slot alongside the normal actions.
      await page.evaluate(() => { document.documentElement.style.fontSize = '200%' })
      await expectPickerLabelToFit(page)
      const header = panel.getByRole('banner')
      expect(await header.evaluate(el => el.scrollWidth <= el.clientWidth && el.scrollHeight <= el.clientHeight + 1)).toBe(true)
      for (const button of await header.getByRole('button').all()) {
        await expect(button).toBeInViewport({ ratio: 1 })
        const box = (await button.boundingBox())!
        expect(Math.min(box.width, box.height)).toBeGreaterThanOrEqual(44)
      }
      const legend = panel.getByLabel('Access legend')
      await expect(legend.locator('svg')).toHaveCount(4)
      expect(await legend.evaluate(el => [...el.querySelectorAll('svg')].every(icon => {
        const { width, height } = icon.getBoundingClientRect()
        return width >= 14 && width === height
      }))).toBe(true)
      await expect(legend).toBeInViewport({ ratio: 1 })
      await page.screenshot({ animations: 'disabled', path: path.resolve(__dirname, '../../.jait/shots/network-tools-320.png') })
    }
    unavailable = true
    await panel.getByRole('button', { name: 'Refresh', exact: true }).click()
    await expect(panel.getByRole('status')).toHaveText('Docker inventory unavailable. Showing network discoveries.')
  })
}

test('topology without a gateway keeps available resources inspectable', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 850 })
  let empty = true
  const pageErrors: string[] = []
  page.on('pageerror', error => pageErrors.push(error.message))
  await page.route('**/api/network/topology', route => route.fulfill({ json: {
    gateway: null,
    devices: [],
    meshNodes: [],
    hosts: empty ? [] : [{
      id: 'host-192.0.2.10', type: 'host', name: 'Example host', ip: '192.0.2.10',
      openPorts: [], sshReachable: false, agentStatus: 'unknown', providers: [], online: true,
    }],
    resources: empty ? [] : [{
      id: 'docker-example', type: 'resource', kind: 'container', name: 'Example web server',
      parentId: 'gateway', icon: 'nginx', category: 'application', online: true, status: 'running',
      source: 'Local Docker inventory', observedAt: '2026-10-15T10:00:00Z', addresses: [],
      facts: [{ label: 'Image', value: 'nginx:alpine' }],
    }],
    scannedAt: null,
  } }))
  await page.goto('/src/e2e-fixtures/network-resources.html')
  const panel = page.locator('#network-resource-fixture')
  await expect(panel.getByText('No devices found')).toBeVisible()
  await expect(panel.getByText('No gateway information available.')).toBeVisible()
  await expect(panel.getByRole('button', { name: 'Discover devices' })).toBeEnabled()

  empty = false
  await panel.getByRole('button', { name: 'Refresh', exact: true }).click()
  await expect(panel.getByLabel('Visible graph nodes')).toHaveText('2 shown')
  const graph = panel.getByRole('group', { name: 'Network graph' })
  await expect(graph.getByRole('button')).toHaveCount(2)
  await expect(graph.locator('path[data-access]')).toHaveCount(0)
  await inspect(page, 'Example host')
  await expect(panel.getByRole('complementary').getByText('192.0.2.10', { exact: true })).toBeVisible()
  await inspect(page, 'Example web server')
  await expect(panel.getByText('nginx:alpine', { exact: true })).toBeVisible()
  await page.screenshot({ animations: 'disabled', path: path.resolve(__dirname, '../../.jait/shots/network-without-gateway.png') })
  expect(pageErrors).toEqual([])
})

const gateway = { id: 'gateway', type: 'gateway', name: 'Studio gateway', ip: '192.0.2.1', platform: 'linux', online: true, version: '1.2.3' }

test('Inspect resource searches by address and selects the right device when names repeat', async ({ page }) => {
  const devices = ['192.0.2.21', '192.0.2.22'].map((ip, index) => ({
    id: `mobile-${index}`, type: 'device', name: 'Mobile', ip, online: true, accessMethods: ['filesystem'],
  }))
  await page.route('**/api/network/topology', route => route.fulfill({ json: { gateway, devices } }))
  await page.goto('/src/e2e-fixtures/network-resources.html')

  const picker = page.getByRole('button', { name: 'Inspect resource' })
  await picker.click()
  const menu = page.getByRole('dialog', { name: 'Inspect resource' })
  const search = menu.getByRole('combobox', { name: 'Find a resource' })
  await expect(search).toBeFocused()
  await expect(menu.getByRole('option', { name: /Mobile/ })).toHaveCount(2)
  await search.fill('192.0.2.22')
  await expect(menu.getByRole('option')).toHaveCount(1)
  await search.press('Enter')
  await expect(menu).toBeHidden()
  await expect(page.getByRole('complementary', { name: 'Node details' }).getByText('192.0.2.22')).toBeVisible()

  await picker.click()
  await expect(menu.getByRole('option', { selected: true })).toContainText('192.0.2.22')
  await search.press('Escape')
  await expect(picker).toBeFocused()
})

for (const width of [1360, 390, 320]) {
  test(`machine access, details and searchable container inventory at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 850 })
    const errors: string[] = []
    const remote: string[] = []
    page.on('pageerror', error => errors.push(error.message))
    await page.route('http://192.0.2.*/**', route => {
      remote.push(route.request().url())
      return route.abort()
    })
    let online = true
    let granted = true
    let unavailable = false
    const resources = Array.from({ length: 64 }, (_, i) => ({
      id: `docker-${i}`, type: 'resource', kind: 'container', name: `studio-web-${String(i).padStart(2, '0')}.edge-service`,
      parentId: 'gateway', icon: 'nginx', category: 'application', online: true, status: 'running',
      source: 'Local Docker inventory', observedAt: '2026-10-15T10:00:00Z', addresses: [`172.17.0.${i + 2}`], facts: [],
    }))
    await page.route('**/api/network/topology', route => {
      expect(route.request().headers().authorization).toBe('Bearer fixture')
      if (unavailable) return route.fulfill({ status: 503, json: { error: 'Unavailable' } })
      return route.fulfill({ json: {
        gateway,
        devices: [
          { id: 'device-1', type: 'device', name: 'Workstation', platform: 'Linux', online, accessMethods: granted ? ['terminal', 'filesystem'] : [] },
          { id: 'device-2', type: 'device', name: 'Studio phone', platform: 'android', online: false, accessMethods: [] },
        ],
        hosts: [
          { id: 'host-10', type: 'host', name: 'Media server', ip: '192.0.2.10', online: true, sshReachable: true, sshVerifiedAt: new Date().toISOString(), sshPort: 22 },
          { id: 'host-20', type: 'host', name: 'Lab server', ip: '192.0.2.20', online: true, openPorts: [22], sshReachable: true, agentStatus: 'running' },
          { id: 'host-30', type: 'host', name: 'Office router', ip: '192.0.2.30', online: null, isRouter: true },
        ], resources, inventory: { status: 'available' },
      } })
    })
    await page.goto('/src/e2e-fixtures/network-resources.html')
    if (width !== 320) await page.evaluate(() => document.documentElement.classList.add('dark'))
    const graph = page.getByRole('group', { name: 'Network graph' })
    const refresh = page.getByRole('button', { name: 'Refresh', exact: true })
    await expect(graph.getByRole('button')).toHaveCount(7)
    await expect(graph.locator('path[data-access]')).toHaveCount(6)
    await expect(graph.locator('path[data-access="node"]')).toHaveCount(1)
    await expect(graph.getByRole('button', { name: 'Studio phone · Offline' })).toBeVisible()
    await expect(graph.getByRole('button', { name: 'Media server · Recent SSH' })).toBeVisible()
    expect(await page.locator('#network-resource-fixture').evaluate(root => root.scrollWidth <= root.clientWidth)).toBe(true)
    await expectPickerLabelToFit(page)
    await page.screenshot({ animations: 'disabled', path: path.resolve(__dirname, `../../.jait/shots/network-access-${width}.png`) })
    const filters = page.getByRole('group', { name: 'Access legend' })
    const offline = filters.getByRole('button', { name: 'Offline: 1' })
    const unknown = filters.getByRole('button', { name: 'Unverified: 2' })
    await offline.click()
    await expect(offline).toHaveAttribute('aria-pressed', 'true')
    await expect(graph.getByRole('button')).toHaveCount(2)
    await expect(graph.locator('path[data-access="offline"]')).toHaveCount(1)
    await expect(page.getByLabel('Visible graph nodes')).toHaveText('2 shown')
    await unknown.press('Enter')
    await expect(offline).toHaveAttribute('aria-pressed', 'false')
    await expect(graph.getByRole('button')).toHaveCount(3)
    await expect(graph.locator('path[data-access="unverified"]')).toHaveCount(2)
    await page.getByRole('button', { name: 'Zoom in' }).click()
    await expect(page.getByLabel('Zoom level')).not.toHaveText('100%')
    await page.getByRole('button', { name: 'Reset zoom' }).click()
    await expect(page.getByLabel('Zoom level')).toHaveText('100%')
    await expect(unknown).toHaveAttribute('aria-pressed', 'true')
    await page.mouse.move(1, 1)
    await page.screenshot({ animations: 'disabled', path: path.resolve(__dirname, `../../.jait/shots/network-filters-${width}.png`) })
    await unknown.click()
    await expect(graph.getByRole('button')).toHaveCount(7)
    await page.getByRole('button', { name: 'Fit graph' }).click()
    await expect.poll(() => graph.evaluate(el => el.scrollWidth <= el.clientWidth + 1 && el.scrollHeight <= el.clientHeight + 1)).toBe(true)
    await graph.getByRole('button', { name: 'Workstation · Jait node' }).click()
    const detail = page.getByRole('complementary', { name: 'Node details' })
    await expect(detail.getByText('Terminal · Files')).toBeVisible()
    granted = false
    await refresh.click()
    await expect(detail.getByText('No access', { exact: true })).toBeVisible()
    await expect(graph.locator('path[data-access="node"]')).toHaveCount(0)
    online = false
    await refresh.click()
    await expect(detail.getByText('Offline', { exact: true })).toBeVisible()
    await page.getByRole('button', { name: 'Close node details' }).click()
    await graph.getByRole('button', { name: 'Lab server · SSH unverified' }).click()
    await expect(detail.getByText(/Login has not been verified/)).toBeVisible()
    await page.getByRole('button', { name: 'Close node details' }).click()
    await filters.getByRole('button', { name: 'Offline: 2' }).click()
    const picker = page.getByRole('button', { name: 'Inspect resource' })
    await picker.focus()
    await picker.press('Enter')
    const input = page.getByRole('combobox', { name: 'Find a resource' })
    await input.fill('not-here')
    await expect(page.getByText('No matching resources')).toBeVisible()
    await input.fill('studio-web-6')
    await expect(page.getByRole('option')).toHaveCount(4)
    await input.press('ArrowDown')
    await page.screenshot({ animations: 'disabled', path: path.resolve(__dirname, `../../.jait/shots/network-picker-${width}.png`) })
    await input.press('Enter')
    await expect(detail.getByRole('heading', { name: 'studio-web-61.edge-service' })).toBeVisible()
    await expect(detail.getByText('172.17.0.63')).toBeVisible()
    await expect(filters.getByRole('button', { pressed: true })).toHaveCount(0)
    await picker.click()
    await expect(page.getByRole('option', { selected: true })).toHaveCount(1)
    await input.press('Escape')
    await expect(input).toBeHidden()
    await expect(detail).toBeVisible()
    await page.getByRole('button', { name: 'Close node details' }).click()
    unavailable = true
    await refresh.click()
    await expect(graph.locator('button[data-access="ssh"]')).toHaveCount(0)
    await expect(graph.getByRole('button', { name: 'Media server · Status unknown' })).toBeVisible()
    expect(remote).toEqual([])
    expect(errors).toEqual([])
  })
}

test('an enrolled SSH check expires on the graph and in open details without a new request', async ({ page }) => {
  const now = Date.parse('2026-10-12T13:00:00Z')
  await page.setViewportSize({ width: 1280, height: 800 })
  await page.clock.install({ time: now })
  const requests: string[] = []
  await page.route('**/api/**', route => {
    const endpoint = new URL(route.request().url()).pathname
    requests.push(endpoint)
    if (endpoint !== '/api/network/topology') return route.abort()
    return route.fulfill({ json: {
      gateway,
      hosts: [{ id: 'host-10', type: 'host', name: 'Media server', ip: '192.0.2.10', online: true, openPorts: [22] }],
      sshChecks: [
        { host: '192.0.2.10', name: 'Media', port: 2222, checkedAt: now - 100_000, expiresAt: now + 20_000 },
        { host: 'builder.example', name: 'Build workstation', port: 22, checkedAt: now - 100_000, expiresAt: now + 20_000 },
      ],
    } })
  })
  await page.goto('/src/e2e-fixtures/network-resources.html')
  const graph = page.getByRole('group', { name: 'Network graph' })
  const detail = page.getByRole('complementary', { name: 'Node details' })
  const links = graph.locator('path[data-access="ssh"]')
  await expect(graph.getByRole('button')).toHaveCount(3)
  await expect(links).toHaveCount(2)
  await graph.getByRole('button', { name: 'Build workstation · Recent SSH' }).click()
  await expect(detail.getByText('builder.example')).toBeVisible()
  await expect(detail.getByRole('button', { name: 'Deploy node' })).toHaveCount(0)
  await graph.getByRole('button', { name: 'Media server · Recent SSH' }).click()
  await expect(detail.getByText(/SSH health check succeeded on port 2222/)).toBeVisible()
  await page.screenshot({ animations: 'disabled', path: path.resolve(__dirname, '../../.jait/shots/network-ssh-health.png') })
  await page.clock.fastForward(20_001)
  await expect(links).toHaveCount(0)
  await expect(detail.getByText('SSH unverified')).toBeVisible()
  await expect(graph.getByRole('button', { name: 'Build workstation · Status unknown' })).toBeVisible()
  expect(requests).toEqual(['/api/network/topology'])
})

test('one reset centers a large filtered map with reduced motion', async ({ page }) => {
  await page.setViewportSize({ width: 1360, height: 820 })
  await page.emulateMedia({ reducedMotion: 'reduce' })
  await page.route('**/api/network/topology', route => route.fulfill({ json: {
    gateway, devices: Array.from({ length: 33 }, (_, id) => ({
      id: 'device-' + id, type: 'device', name: 'Device ' + id, online: true, accessMethods: ['terminal'],
    })),
  } }))
  await page.goto('/src/e2e-fixtures/network-resources.html')
  const graph = page.getByRole('group', { name: 'Network graph' })
  const filter = page.getByRole('button', { name: 'Jait node: 33' })
  const reset = page.getByRole('button', { name: 'Reset zoom' })
  await filter.click()
  await page.getByRole('button', { name: 'Fit graph' }).click()
  await expect.poll(() => graph.evaluate(el => el.scrollHeight <= el.clientHeight + 1)).toBe(true)
  await reset.click()
  await expect(page.getByLabel('Zoom level')).toHaveText('100%')
  await expect(graph.locator('button[data-access="local"]')).toBeInViewport({ ratio: 0.99 })
  await expect(filter).toHaveAttribute('aria-pressed', 'true')
})

test('refresh preserves the viewport, expires stale access and clears private data on sign-out', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 640 })
  await page.clock.install()
  let mode: 'connected' | 'updated' | 'waiting' | 'signed-out' = 'connected'
  await page.route('**/api/network/topology', route => {
    if (mode === 'waiting') return // Leave this one request pending until the client aborts it.
    if (mode === 'signed-out') return route.fulfill({ status: 401, json: {} })
    return route.fulfill({ json: {
      gateway, devices: Array.from({ length: 16 }, (_, id) => ({
        id: 'device-' + id, type: 'device', name: 'Device ' + id, online: true,
        accessMethods: mode === 'updated' && id === 0 ? [] : ['terminal'],
      })),
    } })
  })
  await page.goto('/src/e2e-fixtures/network-resources.html')
  const graph = page.getByRole('group', { name: 'Network graph' })
  const refresh = page.getByRole('button', { name: 'Refresh', exact: true })
  await expect(graph.getByRole('button', { name: 'Device 0 · Jait node' })).toBeVisible()
  await graph.evaluate(el => { el.scrollTop = 320 })
  mode = 'updated'
  await page.clock.fastForward(30_001)
  await expect(graph.getByRole('button', { name: 'Device 0 · No access' })).toBeVisible()
  expect(await graph.evaluate(el => el.scrollTop)).toBe(320)
  const reset = page.getByRole('button', { name: 'Reset zoom' })
  await reset.click()
  await expect(page.getByLabel('Zoom level')).toHaveText('100%')
  await graph.evaluate(el => { el.scrollTop = 320 })
  await reset.click()
  expect(await graph.evaluate(el => el.scrollTop)).toBe(0)
  await page.getByRole('button', { name: 'Jait node: 15' }).click()
  mode = 'waiting'
  await refresh.click()
  await expect(refresh).toBeDisabled()
  await page.clock.fastForward(15_001)
  await expect(page.getByRole('alert')).toContainText('took too long')
  await expect(graph.locator('button[data-access="node"]')).toHaveCount(0)
  await expect(page.getByText('No matching machines')).toBeVisible()
  await page.getByRole('button', { name: 'Jait node: 0', pressed: true }).click()
  await expect(graph.getByRole('button')).toHaveCount(17)
  mode = 'connected'
  await refresh.click()
  await expect(graph.locator('button[data-access="node"]')).toHaveCount(16)
  await graph.getByRole('button', { name: 'Device 0 · Jait node' }).click()
  mode = 'signed-out'
  await refresh.click()
  await expect(graph).toHaveCount(0)
  await expect(page.getByRole('complementary', { name: 'Node details' })).toHaveCount(0)
  await expect(page.getByRole('button', { name: 'Inspect resource' })).toBeDisabled()
})

test('discovery uses authorized service inventory and refreshes the map on return', async ({ page }) => {
  const submitted: string[] = []
  let complete = false
  await page.route('**/api/network/**', route => {
    expect(route.request().method()).toBe('GET')
    expect(route.request().url()).toMatch(/\/api\/network\/topology$/)
    return route.fulfill({ json: { gateway, hosts: complete
      ? [{ id: 'host-test', type: 'host', name: 'Test host', ip: '192.0.2.10', online: true, sshReachable: true }] : [] } })
  })
  await page.route('**/api/security/**', route => {
    const req = route.request()
    const endpoint = new URL(req.url()).pathname
    if (req.method() === 'GET') return route.fulfill({ json: endpoint.endsWith('engines') ? [] : { scopes: [], runs: [], findings: [] } })
    submitted.push(endpoint)
    expect(req.headers().authorization).toBe('Bearer fixture')
    if (endpoint.endsWith('scopes')) {
      expect(req.postDataJSON()).toMatchObject({ targets: ['192.0.2.10'], authorized: true, ports: [22] })
      return route.fulfill({ json: { id: 'owner-scope' } })
    }
    expect(req.postDataJSON()).toEqual({ scopeId: 'owner-scope' })
    complete = true
    return route.fulfill({ json: {
      id: 'run', status: 'completed', startedAt: new Date().toISOString(), scopeId: 'owner-scope',
      observations: [{ target: '192.0.2.10', port: 22, state: 'open', evidenceId: 'one' }], plannedChecks: 1,
      scope: { vantagePoint: 'gateway', expiresAt: new Date(Date.now() + 60_000).toISOString() }, coverageGaps: [],
    } })
  })
  await page.goto('/src/e2e-fixtures/network-resources.html')
  await page.getByRole('button', { name: 'Discover devices' }).click()
  await expect(page.getByRole('tab', { name: 'Service inventory' })).toHaveAttribute('aria-selected', 'true')
  await page.getByLabel('Authorized target IPs').fill('192.0.2.10')
  await page.getByLabel('TCP ports').fill('22')
  const start = page.getByRole('button', { name: 'Start service checks' })
  await expect(start).toBeDisabled()
  expect(submitted).toEqual([])
  await page.getByRole('checkbox', { name: /I own/ }).check()
  await start.click()
  await expect(page.getByRole('heading', { name: 'Assessment completed' })).toBeVisible()
  await page.getByRole('button', { name: 'Back to network' }).click()
  await expect(page.getByRole('button', { name: 'Test host · SSH unverified' })).toBeVisible()
  expect(submitted).toEqual(['/api/security/scopes', '/api/security/assessments'])
})

test.describe('narrow touch screen', () => {
  test.use({ viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true })

  test('lets a touch user inspect a long name and read enlarged labels', async ({ page }) => {
    const name = 'media-pipeline.internal-container-' + 'abc'.repeat(16)
    await page.route('**/api/network/topology', route => route.fulfill({ json: {
      gateway, devices: [{ id: 'desk', type: 'device', name, platform: 'linux', online: true, accessMethods: ['terminal'] }],
      hosts: [{ id: 'db', type: 'host', name: 'Archive', ip: '192.0.2.11', online: true, sshReachable: true }],
    } }))
    await page.goto('/src/e2e-fixtures/network-resources.html')
    const picker = page.getByRole('button', { name: 'Inspect resource' })
    await picker.tap()
    const option = page.getByRole('option').filter({ hasText: name })
    await expect(option).toBeInViewport()
    await option.tap()
    const details = page.getByRole('complementary', { name: 'Node details' })
    await expect(details.getByRole('heading', { name })).toBeVisible()
    await expect(details.getByText('Terminal')).toBeVisible()
    await details.getByRole('button', { name: 'Close node details' }).tap()
    await page.evaluate(() => { document.documentElement.style.fontSize = '200%' })
    const graph = page.getByRole('group', { name: 'Network graph' })
    const machine = graph.getByRole('button', { name: /Archive/ })
    await expect(machine).toBeVisible()
    await expect.poll(() => machine.evaluate(el => el.scrollHeight <= el.clientHeight + 1)).toBe(true)
    await expectPickerLabelToFit(page)
    const action = page.getByRole('button', { name: 'Discover devices' })
    expect((await action.boundingBox())!.y).toBe((await picker.boundingBox())!.y)
    await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/network-large-type.png'), animations: 'disabled' })
    await machine.tap()
    await expect(details.getByText(/Login has not been verified/)).toBeVisible()
    expect(await details.evaluate(el => el.scrollWidth <= el.clientWidth)).toBe(true)
  })
})
