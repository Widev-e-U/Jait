import path from 'node:path'
import { expect, test, type Page } from '@playwright/test'

async function geometry(page: Page) {
  return page.locator('[data-testid^="message-"] [data-message-from="user"]').evaluateAll(elements =>
    elements.filter(el => el.classList.contains('border')).map(el => {
      const { x, y, width, height } = el.getBoundingClientRect()
      return { x, y, width, height }
    }),
  )
}

async function mobileMenuGeometry(page: Page) {
  return page.locator('[data-testid^="message-"] button[aria-label="Message actions"]').evaluateAll(elements => elements.map(el => {
    const { x, y, width, height } = el.getBoundingClientRect()
    return { x, y, width, height }
  }))
}

async function openMenuFromStatus(page: Page) {
  const status = page.getByTestId('message-1').getByTestId('user-message-send-status')
  const bounds = await status.boundingBox()
  expect(bounds).not.toBeNull()
  // Hit the left edge of the indicator, beyond the original dots-only button.
  await page.mouse.click(bounds!.x + 1, bounds!.y + bounds!.height / 2)
  await expect(page.getByRole('menuitem', { name: 'Copy message', exact: true })).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(page.getByRole('menuitem', { name: 'Copy message', exact: true })).toBeHidden()
}

for (const width of [320, 393, 1280]) {
  test(`send status preserves message geometry at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 1000 })
    await page.goto('/src/e2e-fixtures/index.html', { waitUntil: 'domcontentloaded' })
    await page.evaluate(() => import('/src/e2e-fixtures/message-send-status.tsx'))
    await expect(page.getByText('Following reply', { exact: true })).toBeVisible()
    await page.evaluate(() => document.fonts.ready)
    const baseline = await geometry(page)
    const bottomPadding = await page.getByTestId('message-0').locator('[data-message-from="user"]').last().evaluate(el => getComputedStyle(el).paddingBottom)
    expect(bottomPadding).toBe('16px')
    expect(baseline).toHaveLength(3)
    const menus = width < 768 ? await mobileMenuGeometry(page) : []
    const following = await page.getByTestId('following-message').boundingBox()
    await page.getByRole('button', { name: 'Start sending', exact: true }).click()
    const statuses = page.getByTestId('user-message-send-status')
    await expect(statuses).toHaveCount(3)
    await expect(statuses.first().locator('.lucide-clock')).toHaveCount(1)
    await expect(statuses.first()).toHaveAccessibleName('Pending delivery')
    for (let index = 0; index < 3; index++) {
      const bubble = page.getByTestId(`message-${index}`).locator('[data-message-from="user"]').last()
      await page.getByTestId(`message-${index}`).locator('[data-message-from="user"]').first().hover({ position: { x: 1, y: 1 } })
      const layout = await bubble.evaluate((el, mobile) => {
        const rect = el.getBoundingClientRect()
        const status = el.parentElement!.querySelector('[data-testid="user-message-send-status"]')!.getBoundingClientRect()
        const text = el.firstElementChild!.getBoundingClientRect()
        const button = el.parentElement!.querySelector('button')!
        const actions = button.getBoundingClientRect()
        const dots = button.querySelector('svg')!.getBoundingClientRect()
        const paintedBounds = (svg: SVGSVGElement) => {
          const box = svg.getBBox()
          const transform = svg.getScreenCTM()!
          const point = svg.createSVGPoint()
          const stroke = Number(svg.getAttribute('stroke-width') ?? 2) / 2
          point.x = box.x - stroke
          point.y = box.y - stroke
          const start = point.matrixTransform(transform)
          point.x = box.x + box.width + stroke
          point.y = box.y + box.height + stroke
          const end = point.matrixTransform(transform)
          return { left: start.x, right: end.x, top: start.y, bottom: end.y }
        }
        const paintedDots = paintedBounds(button.querySelector('svg')!)
        const paintedChecks = paintedBounds(el.parentElement!.querySelector('[data-testid="user-message-send-status"] svg')!)
        return {
          inside: status.x >= rect.x && status.right <= rect.right && status.bottom <= rect.bottom,
          rightGap: rect.right - status.right,
          bottomGap: rect.bottom - status.bottom,
          clearText: mobile ? actions.left >= text.right : paintedChecks.top >= text.bottom,
          clearActions: paintedChecks.right <= paintedDots.left,
          menuRightGap: rect.right - actions.right,
          menuBottomGap: rect.bottom - actions.bottom,
          visualGap: paintedDots.left - paintedChecks.right,
          statusInsideMenu: status.left >= actions.left && status.right <= actions.right
            && status.top >= actions.top && status.bottom <= actions.bottom,
          menuWidth: actions.width,
          centerOffset: Math.abs((dots.top + dots.bottom - status.top - status.bottom) / 2),
        }
      }, width < 768)
      expect(layout.clearText).toBe(true)
      if (width < 768) {
        expect(layout.clearActions).toBe(true)
        expect(layout.inside).toBe(true)
        expect(Math.abs(layout.menuRightGap)).toBeLessThanOrEqual(2)
        expect(layout.menuBottomGap).toBeCloseTo(2.67, 1)
        expect(layout.statusInsideMenu).toBe(true)
        expect(layout.visualGap).toBeGreaterThan(0)
        expect(layout.menuWidth).toBeCloseTo(29.33, 1)
        expect(layout.centerOffset).toBeLessThan(0.5)
      } else {
        expect(layout.inside).toBe(true)
        expect(layout.rightGap).toBeLessThanOrEqual(10)
        expect(layout.bottomGap).toBeLessThanOrEqual(6)
      }
    }
    expect(await geometry(page)).toEqual(baseline)
    if (width < 768) expect(await mobileMenuGeometry(page)).toEqual(menus)
    expect(await page.getByTestId('following-message').boundingBox()).toEqual(following)
    if (width < 768) {
      await page.getByTestId('message-1').getByRole('button', { name: 'Message actions', exact: true }).click()
      await expect(page.getByRole('menuitem', { name: 'Copy message', exact: true })).toBeVisible()
      await page.keyboard.press('Escape')
      await expect(page.getByRole('menuitem', { name: 'Copy message', exact: true })).toBeHidden()
      await openMenuFromStatus(page)
    }
    await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/', `message-send-status-${width}.png`) })
    await page.getByRole('button', { name: 'Confirm sent', exact: true }).click()
    await expect(statuses.first()).toHaveAttribute('data-send-state', 'sent')
    await expect(statuses.first().locator('.lucide-check')).toHaveCount(1)
    await expect(statuses.first()).toHaveAccessibleName('Accepted by Jait')
    if (width < 768) await openMenuFromStatus(page)
    expect(await geometry(page)).toEqual(baseline)
    if (width < 768) expect(await mobileMenuGeometry(page)).toEqual(menus)
    await page.clock.install()
    await page.clock.fastForward(5000)
    await expect(statuses).toHaveCount(3)
    await expect(statuses.first()).toHaveAttribute('data-send-state', 'sent')
    expect(await geometry(page)).toEqual(baseline)
    if (width < 768) expect(await mobileMenuGeometry(page)).toEqual(menus)
    expect(await page.getByTestId('following-message').boundingBox()).toEqual(following)
    if (width < 768) {
      await page.getByTestId('message-1').screenshot({ path: path.resolve(__dirname, '../../.jait/shots/', `message-send-status-row-${width}.png`) })
    }
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(width)
  })
}

test('the running composer combines activity and stop in one button', async ({ page }) => {
  await page.setViewportSize({ width: 900, height: 640 })
  await page.goto('/src/e2e-fixtures/index.html', { waitUntil: 'domcontentloaded' })
  await page.evaluate(() => import('/src/e2e-fixtures/message-send-status.tsx'))
  await page.evaluate(() => document.documentElement.classList.add('dark'))
  await page.getByRole('button', { name: 'Confirm sent', exact: true }).click()
  const composer = page.getByTestId('chat-composer')
  const stop = composer.getByRole('button', { name: 'Stop generating', exact: true })
  await expect(stop).toBeEnabled()
  await expect(stop.locator('svg')).toHaveCount(2)
  await expect(composer.getByRole('button', { name: 'Sending', exact: true })).toHaveCount(0)

  const bubble = page.getByTestId('message-2').locator('[data-message-from="user"]').last()
  await bubble.hover()
  await expect(bubble.locator('[data-user-message-actions]')).toHaveCSS('opacity', '1')
  await expect(bubble.getByRole('img', { name: 'Accepted by Jait' })).toBeVisible()
  await page.locator('main').screenshot({ path: path.resolve(__dirname, '../../.jait/shots/chat-stop-and-message-actions.png') })

  const input = composer.getByRole('textbox')
  await input.fill('A follow-up')
  const queue = composer.getByRole('button', { name: 'Add to queue (Enter)' })
  await expect(queue).toBeEnabled()
  const loadingHistory = page.getByRole('button', { name: 'Toggle history loading' })
  await loadingHistory.click()
  await expect(queue).toHaveCount(0)
  await expect(composer.getByRole('button', { name: 'More send options' })).toHaveCount(0)
  await expect(composer.locator('svg[class*="animate-spin"]')).toHaveCount(1)
  await expect(stop).toBeEnabled()
  await loadingHistory.click()
  await expect(queue).toBeEnabled()
  await stop.press('Enter')
  await expect(composer.getByRole('button', { name: 'Send message', exact: true })).toBeEnabled()
  await expect(stop).toHaveCount(0)
})
