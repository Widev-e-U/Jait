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

    const pickerBox = (await picker.boundingBox())!
    const pickerCenterY = pickerBox.y + pickerBox.height / 2
    const iconCenters = await picker.locator('svg').evaluateAll((icons) => icons.map((icon) => {
      const { top, height } = icon.getBoundingClientRect()
      return top + height / 2
    }))
    expect(iconCenters).toHaveLength(2)
    for (const centerY of iconCenters) {
      expect(Math.abs(centerY - pickerCenterY)).toBeLessThan(1)
    }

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

test('terminal tab menu closes the requested tabs and supports keyboard access', async ({ page }) => {
  await page.setViewportSize({ width: 900, height: 420 })
  await page.goto(fixture)
  const tabs = page.getByRole('tablist', { name: 'Terminals' })
  const middle = tabs.getByRole('tab', { name: /51f44a1c/ })
  const menu = page.getByRole('menu')

  await middle.click({ button: 'right' })
  await expect(menu).toBeVisible()
  await expect(page.getByRole('tab', { name: /d02f6b82/, includeHidden: true })).toHaveAttribute('aria-selected', 'true')
  if (process.env.JAIT_TERMINAL_MENU_SCREENSHOT) {
    await expect(page.locator('.xterm')).toBeVisible()
    await page.screenshot({ path: process.env.JAIT_TERMINAL_MENU_SCREENSHOT, clip: { x: 0, y: 0, width: 560, height: 280 }, animations: 'disabled' })
  }
  await menu.getByRole('menuitem', { name: 'Close terminals to the right' }).click()
  await expect(tabs.getByRole('tab')).toHaveCount(3)

  await middle.press('Shift+F10')
  await expect(menu.getByRole('menuitem', { name: 'Close terminals to the right' })).toBeDisabled()
  await page.keyboard.press('Escape')
  await expect(middle).toBeFocused()
  await middle.press('Shift+F10')
  await menu.getByRole('menuitem', { name: 'Close other terminals' }).click()
  await expect(tabs.getByRole('tab')).toHaveCount(1)
  await expect(middle).toHaveAttribute('aria-selected', 'true')

  await middle.click({ button: 'right' })
  await expect(menu.getByRole('menuitem', { name: 'Close other terminals' })).toBeDisabled()
  await menu.getByRole('menuitem', { name: 'Close all terminals' }).click()
  await expect(tabs.getByRole('tab')).toHaveCount(0)
  await expect(page.getByRole('button', { name: 'New terminal', exact: true })).toBeFocused()
})

test('terminal displays OSC 7501 reports and answers only live queries', async ({ page }) => {
  const terminalId = 'term-d02f6b82'
  const inputs: string[] = []
  const osc = (pairs: string, end = '\x1b\\') => `\x1b]7501;${pairs}${end}`
  const text = (value: string) => Buffer.from(value).toString('base64')
  await page.setViewportSize({ width: 480, height: 420 })
  await page.routeWebSocket('**/*', socket => {
    let seq = 0
    const output = (data: string, replay = false) => socket.send(JSON.stringify({
      type: 'surface.connected',
      payload: { type: 'terminal.output', terminalId, data, replay, seq: ++seq, streamId: terminalId },
    }))
    socket.onMessage(raw => {
      const message = JSON.parse(String(raw))
      if (message.type === 'terminal.subscribe') {
        output('~/workspace $ deploy staging\r\nPreparing rollout…\r\n' + osc('?'), true)
        output(osc('state=working:app=deploy:progress=65') + '\x1b]75')
        output(`01;state=blocked:id=review:kind=permission:title=${text('Staging deploy')}:msg=${text('Approve the rollout in the terminal.')}` + '\x07')
        output(osc('?', '\x07') + '\x1b[c')
      }
      if (message.type !== 'terminal.input') return
      inputs.push(message.data)
      if (message.data === 'p') output('\x1b]133;A\x07')
      if (message.data === 'd') output(osc('state=done:app=deploy:msg=' + text('Rollout complete.')))
      if (message.data === 'w') output(osc('state=working:id=verify'))
      if (message.data === 'e') socket.send(JSON.stringify({ type: 'surface.connected', payload: { type: 'terminal.exit', terminalId } }))
      if (message.data === 'r') output('\x1bc')
    })
  })
  await page.goto(`${fixture}?live`)
  const summary = page.getByRole('button', { name: 'Terminal program status' })
  await expect(summary).toContainText('Waiting for input')
  await expect(summary).toContainText('Staging deploy')
  await expect.poll(() => inputs.filter(data => data.startsWith('\x1b]7501;'))).toEqual([osc('?')])
  await expect.poll(() => inputs.findIndex(data => data.startsWith('\x1b[?'))).toBeGreaterThan(0)
  await summary.click()
  await expect(page.getByRole('list', { name: 'Program reports from this terminal' })).toContainText('Permission')
  await expect(page.getByText('65%', { exact: true })).toBeVisible()
  if (process.env.JAIT_OSC_SCREENSHOT) {
    await page.screenshot({ path: process.env.JAIT_OSC_SCREENSHOT })
  }
  await page.locator('.xterm-helper-textarea').focus()
  await page.keyboard.press('p')
  await expect(summary).toHaveCount(0)
  await page.keyboard.press('d')
  await expect(summary).toContainText('Rollout complete.')
  await page.keyboard.press('w')
  await expect(summary).toContainText('Working')
  await page.keyboard.press('e')
  await expect(summary).toContainText('Rollout complete.')
  await page.keyboard.press('r')
  await expect(summary).toHaveCount(0)
})
