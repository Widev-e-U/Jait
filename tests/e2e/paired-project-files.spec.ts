import { expect, test } from '@playwright/test'
import { resolve } from 'node:path'

for (const mobile of [false, true]) {
  test(`paired files stay scoped and read-only on ${mobile ? 'mobile' : 'desktop'}`, async ({ page }) => {
    const calls: string[] = []
    const errors: string[] = []
    page.on('pageerror', error => errors.push(error.message))
    await page.route('**/api/**', route => {
      const { pathname, searchParams } = new URL(route.request().url())
      const path = searchParams.get('path')
      if (pathname.startsWith('/api/project/')) {
        calls.push(`${pathname} ${searchParams.get('surfaceId')} ${path}`)
      }
      if (pathname === '/api/project/list') {
        return route.fulfill({ json: { entries: ['docs/', 'src/', 'README.md', 'package.json'] } })
      }
      if (pathname === '/api/project/read') {
        return route.fulfill({ json: { content: '# evn\n\nSample project on devbox.\n\n## Getting started\n\nSee the guides in `docs/` and the examples in `src/`.\n' } })
      }
      if (pathname.startsWith('/api/git/')) {
        errors.push(pathname)
        const empty = { files: [], insertions: 0, deletions: 0 }
        return route.fulfill({ json: { branch: 'main', index: empty, workingTree: empty, aheadCount: 0, behindCount: 0 } })
      }
      return route.fulfill({ json: {} })
    })
    await page.setViewportSize(mobile ? { width: 390, height: 730 } : { width: 760, height: 495 })
    await page.emulateMedia({ reducedMotion: 'reduce' })
    await page.goto(`/src/e2e-fixtures/editor-panel.html?paired${mobile ? '&mobile' : ''}`)
    await expect(page.getByText('Read only', { exact: true })).toBeVisible()
    await expect(page.getByRole('button', { name: 'New file in project root' })).toHaveCount(0)
    const file = page.getByText('README.md', { exact: true }).first()
    if (!mobile) {
      await file.click({ button: 'right' })
      await expect(page.getByText('Copy Path', { exact: true }).first()).toBeVisible()
      await expect(page.getByText('Delete', { exact: true })).toHaveCount(0)
    }
    await file.click()
    if (!mobile) {
      const tab = page.locator('[data-tab-id="file:/work/evn/README.md"]')
      await expect(tab).toBeVisible()
      await expect(tab).toHaveAttribute('draggable', 'false')
      await tab.click({ button: 'right' })
      await expect(page.getByText('Close Others', { exact: true })).toBeVisible()
      await expect(page.getByText('Move to New Window', { exact: true })).toHaveCount(0)
      await page.getByText('Read only', { exact: true }).click()
    }
    await expect(page.getByText('Sample project on devbox.', { exact: false }).first()).toBeVisible()
    await expect(page.getByRole('button', { name: 'Source', exact: true })).toBeVisible()
    await expect(page.getByRole('button', { name: 'Edit', exact: true })).toHaveCount(0)
    expect(calls).toContain('/api/project/list paired-evn /work/evn')
    expect(calls).toContain('/api/project/read paired-evn /work/evn/README.md')
    expect(calls.filter(call => call.includes(' null '))).toEqual([])
    expect(errors).toEqual([])
    await page.screenshot({ path: resolve(__dirname, `../../.jait/shots/paired-project-files-${mobile ? 'mobile' : 'desktop'}.png`), animations: 'disabled' })
  })
}

test('a denied folder never retries on the gateway', async ({ page }) => {
  const scopes: (string | null)[] = []
  await page.route('**/api/**', route => {
    const url = new URL(route.request().url())
    if (url.pathname !== '/api/project/list') return route.fulfill({ json: {} })
    scopes.push(url.searchParams.get('surfaceId'))
    if (scopes.length === 1) return route.fulfill({ status: 403, json: { error: 'FOLDER_ACCESS_REQUIRED' } })
    return route.fulfill({ json: { entries: ['README.md'] } })
  })
  await page.setViewportSize({ width: 760, height: 495 })
  await page.goto('/src/e2e-fixtures/editor-panel.html?paired')
  await expect(page.getByRole('status').filter({ hasText: 'renew access' })).toBeVisible()
  const retry = page.getByRole('button', { name: 'Try again', exact: true })
  await expect(retry).toBeVisible()
  expect(scopes).toEqual(['paired-evn'])
  await page.screenshot({ path: resolve(__dirname, '../../.jait/shots/paired-project-files-retry.png'), animations: 'disabled' })
  await retry.click()
  await expect(page.getByText('README.md', { exact: true })).toBeVisible()
  await expect(retry).toHaveCount(0)
  expect(scopes).toEqual(['paired-evn', 'paired-evn'])
})
