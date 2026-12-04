import { expect, test } from '@playwright/test'
import path from 'node:path'

const shots = path.resolve(__dirname, '../../.jait/shots')

for (const width of [390, 1280]) {
  test(`Approve all switches to Full access at ${width}px`, async ({ page }) => {
    const request = {
      id: 'sample-request',
      sessionId: 'sample-chat',
      toolName: 'file.read',
      summary: 'Read project notes',
      preview: {},
      risk: 'low',
      status: 'pending',
    }
    let rejectApproval = true
    await page.route('**/api/consent/pending/sample-chat', (route) => route.fulfill({ json: { requests: [request] } }))
    await page.route('**/api/consent/sample-request/approve-all', (route) => {
      expect(route.request().method()).toBe('POST')
      if (rejectApproval) return route.fulfill({ status: 500, json: {} })
      return route.fulfill({ json: { requestIds: [request.id] } })
    })
    await page.setViewportSize({ width, height: 800 })
    const fixture = '/src/e2e-fixtures/index.html'
    await page.goto(width === 390 ? `${fixture}?compact` : fixture, { waitUntil: 'domcontentloaded' })
    await page.evaluate(() => import('/src/e2e-fixtures/composer-approval.tsx'))
    const approveAll = page.getByRole('button', { name: 'Approve all and switch to Full access' })
    const supervised = page.getByRole('button', { name: 'Runtime: Supervised' })
    await expect(supervised).toBeVisible()
    await approveAll.click()
    await expect(approveAll).toBeEnabled()
    await expect(supervised).toBeVisible()
    rejectApproval = false
    await approveAll.click()
    await expect(approveAll).toHaveCount(0)
    const fullAccess = page.getByRole('button', { name: 'Runtime: Full access' })
    await expect(fullAccess).toBeVisible()
    await expect(page.getByRole('button', { name: /Auto-approved/ })).toHaveCount(0)
    if (width === 1280) await page.locator('main').screenshot({ path: path.join(shots, 'composer-full-access.png') })
    await fullAccess.click()
    await expect(page.getByRole('menuitem', { name: /Supervised/ })).toBeVisible()
    await page.getByRole('menuitem', { name: /Supervised/ }).click()
    await expect(supervised).toBeVisible()
  })
}
