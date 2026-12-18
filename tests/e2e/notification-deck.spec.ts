import { expect, test } from '@playwright/test'

test('web notifications stack down from the top right and can be dismissed independently', async ({ page }) => {
  await page.goto('/src/e2e-fixtures/notification-deck.html')
  await page.getByRole('button', { name: 'Add notifications' }).click()
  const cards = page.locator('[data-sonner-toast]')
  await expect(cards).toHaveCount(3)
  await expect(cards.first()).toHaveAttribute('data-expanded', 'true')
  await expect.poll(() => cards.evaluateAll(elements => {
    const boxes = elements.map(element => element.getBoundingClientRect())
    return Math.abs(boxes[0].top - 16) < 1
      && boxes.every((box, index) => Math.abs(window.innerWidth - box.right - 16) < 1
        && (index === 0 || Math.abs(box.top - boxes[index - 1].bottom - 8) < 1))
  })).toBe(true)
  const first = cards.filter({ hasText: 'First notification' })
  await expect(first.getByRole('button', { name: 'Mark as read' })).toBeVisible()
  await expect(first.getByRole('button', { name: 'Open' })).toBeVisible()
  await cards.filter({ hasText: 'Second notification' }).getByRole('button', { name: 'Close toast' }).click()
  await expect(cards).toHaveCount(2)
})


test.describe('mobile notification swipes', () => {
  test.use({ hasTouch: true, isMobile: true, viewport: { width: 390, height: 720 } })

  for (const direction of ['left', 'right'] as const) {
    test(`dismisses a notification by swiping ${direction} from its message`, async ({ page, browserName }) => {
      test.skip(browserName !== 'chromium', 'Uses Chromium to dispatch touch gestures')
      await page.goto('/src/e2e-fixtures/notification-deck.html')
      await page.getByRole('button', { name: 'Add notifications' }).tap()

      const cards = page.locator('[data-sonner-toast]')
      const card = cards.filter({ hasText: 'First notification' })
      const message = card.locator('[data-description]')
      await message.tap({ trial: true })
      const { x, y, width, height } = (await message.boundingBox())!
      const start = { x: x + width / 2, y: y + height / 2 }
      const cardX = (await card.boundingBox())!.x
      const sign = direction === 'left' ? -1 : 1
      const touch = await page.context().newCDPSession(page)
      await touch.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [start] })
      await expect(card).toHaveAttribute('data-swiping', 'true')
      for (const distance of [12, 35, 75]) {
        await touch.send('Input.dispatchTouchEvent', {
          type: 'touchMove',
          touchPoints: [{ x: start.x + sign * distance, y: start.y + distance / 10 }],
        })
      }
      await expect.poll(() => card.evaluate(element => element.getBoundingClientRect().x))
        .toBeCloseTo(cardX + sign * 75, 0)
      await touch.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] })

      await expect(card).toHaveCount(0)
      await expect(cards).toHaveCount(2)
    })
  }
})

test('notification progress is centered and stays visible until the operation completes', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  await page.clock.install()
  await page.goto('/src/e2e-fixtures/notification-deck.html')
  await page.getByRole('button', { name: 'Start backup' }).click()
  const progress = page.locator('[data-sonner-toast]').filter({ hasText: 'Backing up workspace' })
  await expect(progress).toBeVisible()
  const icon = progress.locator('[data-icon]')
  await expect(icon.locator('.loading-indicator')).toBeVisible()
  await expect.poll(() => icon.evaluate(element => {
    const tile = element.getBoundingClientRect()
    const loader = element.querySelector('.loading-indicator')!.getBoundingClientRect()
    const horizontalOffset = (loader.left + loader.width / 2) - (tile.left + tile.width / 2)
    const verticalOffset = (loader.top + loader.height / 2) - (tile.top + tile.height / 2)
    return Math.max(Math.abs(horizontalOffset), Math.abs(verticalOffset))
  })).toBeLessThan(1)
  await page.clock.fastForward(10_000)
  await expect(progress).toBeVisible()
  await page.getByRole('button', { name: 'Finish backup' }).click()
  await expect(page.locator('[data-sonner-toast]').filter({ hasText: 'Backup finished' })).toBeVisible()
  await expect(progress).toHaveCount(0)
  await page.clock.fastForward(1_000)
  await expect(page.locator('[data-sonner-toast]')).toHaveCount(0)
})

for (const width of [390, 1280]) {
  test(`agent previews wrap below the avatar and expand in the stack and inbox at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 720 })
    await page.goto('/src/e2e-fixtures/notification-deck.html')
    await page.getByRole('button', { name: 'Add notifications' }).click()
    await page.getByRole('button', { name: 'Add agent reply' }).click()
    const card = page.locator('[data-sonner-toast]').filter({ hasText: 'Sir Push-a-Lot' })
    const next = page.locator('[data-sonner-toast]').filter({ hasText: 'Third notification' })
    const body = card.locator('.agent-identity-toast-body')
    await expect(body).toHaveCSS('-webkit-line-clamp', '3')
    await expect.poll(() => body.evaluate(element => {
      const range = document.createRange()
      range.selectNodeContents(element)
      const [first, second] = range.getClientRects()
      return first.left > second.left && second.left === element.getBoundingClientRect().left
        && element.scrollHeight > element.clientHeight
    })).toBe(true)
    await card.hover()
    await expect(body).toHaveCSS('-webkit-line-clamp', 'none')
    const expanded = (await card.boundingBox())!
    expect((await next.boundingBox())!.y).toBeGreaterThan(expanded.y + expanded.height)
    await page.mouse.move(0, 0)
    await expect(body).toHaveCSS('-webkit-line-clamp', '3')
    await card.getByRole('button', { name: 'View reply' }).focus()
    await expect(body).toHaveCSS('-webkit-line-clamp', 'none')
    await page.getByRole('button', { name: 'Notifications, 1 unread', exact: true }).click()
    const preview = page.locator('.notification-preview')
    await expect(preview).toHaveCSS('-webkit-line-clamp', '3')
    await preview.hover()
    await expect(preview).toHaveCSS('-webkit-line-clamp', 'none')
    await page.mouse.move(0, 0)
    await expect(preview).toHaveCSS('-webkit-line-clamp', '3')
  })
}
