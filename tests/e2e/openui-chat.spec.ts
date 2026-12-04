import fs from 'node:fs'
import path from 'node:path'
import { test, expect } from '@playwright/test'

const shotsDir = path.resolve(__dirname, '../../.jait/shots')

test('renders streamed OpenUI, then supports local and interactive reply actions', async ({ page }) => {
  await page.goto('/openui-chat.html')
  await expect(page.getByRole('heading', { name: 'Status', exact: true })).toBeVisible()
  await expect(page.getByText('Done', { exact: true })).toBeVisible()
  await expect(page.getByText('Latency by Service', { exact: true })).toBeVisible()
  await page.getByRole('button', { name: 'Finish stream' }).click()
  await expect(page.getByText('After', { exact: true })).toBeVisible()

  fs.mkdirSync(shotsDir, { recursive: true })
  await page.screenshot({ path: path.join(shotsDir, 'openui-showcase.png'), fullPage: true })

  // Local checklist and details interactions
  await page.getByLabel('Review').check()
  await expect(page.getByLabel('Review')).toBeChecked()
  await page.getByText('Notes', { exact: true }).click()
  await expect(page.getByText('Ready to review', { exact: true })).toBeVisible()

  // ActionButton sends a visible chat reply
  await page.getByRole('button', { name: 'Run healthcheck' }).click()
  await expect(page.getByLabel('Sent replies')).toContainText('Run bun run healthcheck')

  // Tab switching and interactive Form submission
  await page.getByRole('tab', { name: 'Configure' }).click()
  await expect(page.getByText('Quick Release Form', { exact: true })).toBeVisible()
  await page.getByLabel('Target branch').fill('release/openui')
  await page.getByLabel('Version bump').selectOption('minor')
  await page.getByRole('button', { name: 'Send choices' }).click()
  await expect(page.getByLabel('Sent replies')).toContainText('Submitted "Quick Release Form":')
  await expect(page.getByLabel('Sent replies')).toContainText('- Target branch: release/openui')
  await expect(page.getByLabel('Sent replies')).toContainText('- Version bump: minor')
  await expect(page.getByLabel('Sent replies')).toContainText('- Run E2E suite: Yes')

  await expect(page.getByText('OpenUI source')).toHaveCount(0)
})

for (const layout of ['segmented', 'plain']) {
  test(`aligns the mobile OpenUI controls and message toolbar (${layout})`, async ({ page }) => {
    await page.setViewportSize({ width: 360, height: 640 })
    await page.goto(`/openui-chat.html?layout=${layout}`)
    const response = page.locator('.group\\/message[data-message-from="assistant"]')
    const memory = response.getByRole('button', { name: 'Memory 1' })
    const menu = response.getByRole('button', { name: 'Message actions' })
    const action = response.getByRole('button', { name: /Partnerliste aktualisieren/ })

    await expect(memory).toBeVisible()
    await expect(menu).toBeVisible()
    const memoryBox = (await memory.boundingBox())!
    const menuBox = (await menu.boundingBox())!
    expect(Math.abs(memoryBox.y + memoryBox.height / 2 - (menuBox.y + menuBox.height / 2))).toBeLessThan(1)
    expect(memoryBox.x + memoryBox.width).toBeLessThan(menuBox.x)

    const file = response.getByRole('button', { name: 'Standortkonzept-Neufeld.html', exact: true })
    await expect(file.locator('svg.lucide-file-text')).toBeVisible()
    await expect(response.getByRole('button', { name: 'index.html', exact: true })).toBeVisible()
    await expect(response.getByRole('cell', { name: 'Lageplan', exact: true })).toBeVisible()

    const iconBox = (await action.locator('svg').boundingBox())!
    const labelBox = (await action.locator('span').boundingBox())!
    expect(labelBox.height).toBeGreaterThan(20)
    expect(Math.abs(iconBox.y + iconBox.height / 2 - (labelBox.y + labelBox.height / 2))).toBeLessThan(1)
    await expect(response.getByText('OpenUI source')).toHaveCount(0)

    if (layout === 'segmented') {
      fs.mkdirSync(shotsDir, { recursive: true })
      await page.screenshot({ path: path.join(shotsDir, 'openui-message-mobile.png') })
    }

    await memory.click()
    await expect(response.getByRole('button', { name: 'Projekt-Notiz' })).toBeVisible()
    await file.click()
    await expect(page.getByLabel('Opened project file')).toHaveText('planung/Standortkonzept-Neufeld.html')
    await action.click()
    await expect(page.getByText('Aktualisiere die Partnerliste', { exact: true })).toBeVisible()
    await menu.click()
    await expect(page.getByRole('menuitem', { name: 'Copy message' })).toBeVisible()
  })
}
