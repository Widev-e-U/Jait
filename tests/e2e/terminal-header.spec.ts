import { expect, test } from '@playwright/test'

const fixture = '/src/e2e-fixtures/terminal-header.html'

test.describe('mobile terminal header', () => {
  test.use({ hasTouch: true, isMobile: true, viewport: { width: 320, height: 640 } })

  test('keeps waiting terminals and toolbar actions usable at 320 px', async ({ page }) => {
    await page.goto(fixture)
    const picker = page.getByRole('button', { name: /Switch terminal/ })
    const create = page.getByRole('button', { name: 'New terminal', exact: true })
    const shells = page.getByRole('button', { name: 'Select shell type' })
    const closePanel = page.getByRole('button', { name: 'Close terminal panel' })
    await expect(picker).toHaveText(/d02f6b82.*Waiting/)

    let rightEdge = 0
    for (const control of [picker, create, shells, closePanel]) {
      const box = (await control.boundingBox())!
      expect(box.width).toBeGreaterThanOrEqual(44)
      expect(box.height).toBeGreaterThanOrEqual(44)
      expect(box.x).toBeGreaterThanOrEqual(rightEdge)
      rightEdge = box.x + box.width
    }
    expect(rightEdge).toBeLessThanOrEqual(320)
    expect(await picker.getByText('d02f6b82').evaluate((label) => label.scrollWidth <= label.clientWidth)).toBe(true)

    await picker.tap()
    await expect(page.getByRole('menuitemradio', { name: /d02f6b82.*Waiting/ })).toHaveAttribute('aria-checked', 'true')
    await page.getByRole('menuitemradio', { name: /b3e20ac4.*Waiting/ }).tap()
    await expect(picker).toHaveText(/b3e20ac4.*Waiting/)

    await picker.press('Enter')
    await expect(page.getByRole('menu')).toBeVisible()
    await page.keyboard.press('Escape')
    await expect(picker).toBeFocused()

    await picker.tap()
    await page.getByRole('menuitem', { name: 'Close terminal', exact: true }).tap()
    await expect(picker).toContainText('503ce9b3')
    await picker.tap()
    await expect(page.getByRole('menuitemradio', { name: /b3e20ac4/ })).toHaveCount(0)
    await page.keyboard.press('Escape')

    await shells.tap()
    await page.getByRole('menuitem', { name: 'Zsh' }).tap()
    await expect(picker).toContainText('zsh-4')
    await create.tap()
    await expect(picker).toContainText('bash-5')
    await closePanel.tap()
    await expect(page.getByText('Terminal panel closed')).toBeVisible()
  })

  test('reflows with larger text at 390 px', async ({ page }) => {
    await page.setViewportSize({ width: 390, height: 844 })
    await page.goto(fixture)
    await page.addStyleTag({ content: 'html { font-size: 200%; }' })
    const picker = page.getByRole('button', { name: /Switch terminal/ })
    await expect(picker.getByText('d02f6b82')).toBeVisible()
    expect(await picker.getByText('d02f6b82').evaluate((label) => label.scrollWidth <= label.clientWidth)).toBe(true)
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(390)
    await page.getByRole('button', { name: 'Select shell type' }).tap()
    await expect(page.getByRole('menuitem', { name: 'Bash' })).toBeVisible()
  })
})

test('desktop terminal tabs keep their labels in a narrow pane', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 })
  await page.goto(fixture)
  const tabs = page.getByRole('tablist', { name: 'Terminals' })
  const waitingTab = tabs.getByRole('tab', { name: /d02f6b82.*Waiting/ })
  await expect(waitingTab).toHaveAttribute('aria-selected', 'true')
  expect(await waitingTab.getByText('d02f6b82').evaluate((label) => label.scrollWidth <= label.clientWidth)).toBe(true)
  expect(await tabs.evaluate((list) => list.scrollWidth > list.clientWidth)).toBe(true)
  const lastTab = tabs.getByRole('tab', { name: /cb73f012/ })
  await lastTab.press('Enter')
  await expect(lastTab).toHaveAttribute('aria-selected', 'true')
  await lastTab.getByRole('button', { name: 'Close terminal' }).press('Enter')
  await expect(lastTab).toHaveCount(0)
})
