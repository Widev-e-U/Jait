import { expect, test, type Page } from '@playwright/test'
import path from 'node:path'

test.use({ launchOptions: { ignoreDefaultArgs: ['--hide-scrollbars'] } })

const MESSAGE_SELECTOR = '[data-message-from="assistant"]'
const USER_BUBBLE_SELECTOR = '[data-message-from="user"] [data-message-from="user"]'
const COMPOSER_EDITOR_SELECTOR = '[data-testid="chat-composer"] [contenteditable="true"]'

const viewports = [
  { name: 'wide', width: 1440, height: 1000 },
  { name: 'standard', width: 900, height: 900 },
  { name: 'rail-threshold', width: 980, height: 900 },
  { name: 'gutter', width: 1200, height: 900 },
  { name: 'mobile', width: 393, height: 851 },
]

async function openAlignmentFixture(page: Page) {
  await page.goto('/src/e2e-fixtures/index.html', { waitUntil: 'domcontentloaded' })
  await page.evaluate(() => import('/src/e2e-fixtures/chat-column-alignment.tsx'))
  await expect(page.locator(MESSAGE_SELECTOR).first()).toBeVisible()
  const editor = page.locator(COMPOSER_EDITOR_SELECTOR)
  await expect(editor).toBeVisible()
  await editor.click()
  await editor.pressSequentially('Aligned prompt text')
  await expect(editor).toContainText('Aligned prompt text')
  return editor
}

for (const viewport of viewports.filter(({ name }) => name === 'wide' || name === 'mobile')) {
  test(`a short chat starts with its opening prompt at the top on ${viewport.name}`, async ({ page }) => {
    await page.setViewportSize({ width: viewport.width, height: viewport.height })
    await page.goto('/src/e2e-fixtures/index.html?firstPrompt')
    await page.evaluate(() => import('/src/e2e-fixtures/chat-column-alignment.tsx'))
    const scroll = page.locator('[data-conversation-scroll]')
    await expect(scroll.locator(USER_BUBBLE_SELECTOR)).toBeVisible()
    await expect(scroll.locator(MESSAGE_SELECTOR).first()).toBeVisible()
    const offset = await scroll.locator('[data-index="0"]').evaluate(row => {
      const viewport = row.closest('[data-conversation-scroll]')!
      return row.getBoundingClientRect().top - viewport.getBoundingClientRect().top
    })
    expect(offset).toBe(viewport.name === 'mobile' ? 48 : 24)
    if (viewport.name === 'wide') {
      await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/chat-opening-prompt.png') })
    }
  })
}

for (const viewport of viewports) {
  test(`message edges align with the composer at ${viewport.name}`, async ({ page }) => {
    await page.setViewportSize({ width: viewport.width, height: viewport.height })
    const editor = await openAlignmentFixture(page)
    const userText = page.locator(USER_BUBBLE_SELECTOR).getByText('A right aligned user message', { exact: true })
    const assistantText = page.locator(MESSAGE_SELECTOR).first().getByText('Assistant message aligned with the composer.', { exact: true })
    const fontSize = await userText.evaluate(element => getComputedStyle(element).fontSize)
    await expect(editor).toHaveCSS('font-size', fontSize)
    await expect(assistantText).toHaveCSS('font-size', fontSize)

    const rail = page.getByRole('navigation', { name: 'Chat message navigation' })
    if (viewport.width >= 980) {
      await expect(rail).toBeVisible()
      const marker = (await rail.getByRole('button').first().locator('span').boundingBox())!
      expect(marker.x).toBeGreaterThanOrEqual((viewport.width + 896) / 2)
    } else {
      await expect(rail).toBeHidden()
    }

    const assistant = await page.locator(MESSAGE_SELECTOR).first().boundingBox()
    const assistantContent = await page.locator('[data-message-from="assistant"] [data-message-from="assistant"]').boundingBox()
    const userBubble = await page.locator(USER_BUBBLE_SELECTOR).boundingBox()
    const column = await page.getByTestId('fixture-composer-column').boundingBox()
    expect(assistant).not.toBeNull()
    expect(assistantContent).not.toBeNull()
    expect(userBubble).not.toBeNull()
    expect(column).not.toBeNull()
    expect(Math.abs(assistant!.x - column!.x)).toBeLessThanOrEqual(1)
    expect(Math.abs(userBubble!.x + userBubble!.width - column!.x - column!.width)).toBeLessThanOrEqual(1)
    expect(Math.abs(assistant!.x + assistant!.width - column!.x - column!.width)).toBeLessThanOrEqual(1)
    const assistantEnd = viewport.name === 'mobile'
      ? (await page.locator(MESSAGE_SELECTOR).first().getByRole('button', { name: 'Message actions' }).boundingBox())!
      : assistantContent!
    expect(Math.abs(assistantEnd.x + assistantEnd.width - column!.x - column!.width)).toBeLessThanOrEqual(1)

    await page.screenshot({
      path: path.resolve(__dirname, `../../.jait/shots/chat-column-alignment-${viewport.name}.png`),
      fullPage: false,
    })
  })
}


test('scroll to latest remains clickable beside the message rail', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 })
  await page.goto('/src/e2e-fixtures/index.html?long', { waitUntil: 'domcontentloaded' })
  await page.evaluate(() => import('/src/e2e-fixtures/chat-column-alignment.tsx'))
  const rail = page.getByRole('navigation', { name: 'Chat message navigation' })
  await expect(rail).toBeVisible()
  const scroller = page.locator('.chat-conversation-viewport .overflow-y-auto').first()
  await expect(scroller).toBeVisible()
  await expect.poll(() => scroller.evaluate((element) => element.scrollTop)).toBeGreaterThan(0)
  await scroller.hover()
  await page.mouse.wheel(0, -2000)
  const button = page.getByRole('button', { name: 'Scroll to latest message' })
  await expect(button).toBeVisible()
  const buttonBox = await button.boundingBox()
  const railBox = await rail.boundingBox()
  expect(buttonBox!.x + buttonBox!.width).toBeLessThanOrEqual(railBox!.x)
  await button.click()
  await expect(button).toBeHidden()
})

test('message rail hover does not animate layout dimensions', async ({ page, browserName }) => {
  await page.setViewportSize({ width: 1440, height: 820 })
  await page.goto('/src/e2e-fixtures/index.html?long', { waitUntil: 'domcontentloaded' })
  await page.evaluate(() => import('/src/e2e-fixtures/chat-column-alignment.tsx'))
  const rail = page.getByRole('navigation', { name: 'Chat message navigation' })
  const ticks = rail.getByRole('button')
  await expect(ticks).toHaveCount(8)
  const centers = await ticks.evaluateAll(buttons => buttons.map(button => {
    const { x, y, width, height } = button.getBoundingClientRect()
    return [x + width / 2, y + height / 2] as const
  }))
  const session = browserName === 'chromium' ? await page.context().newCDPSession(page) : null
  await session?.send('Performance.enable')
  const before = await session?.send('Performance.getMetrics')
  const animatedProperties = new Set<string>()
  for (const [x, y] of [...centers, ...centers.slice(0, -1).reverse()]) {
    await page.mouse.move(x, y)
    const properties = await rail.evaluate(element => element.getAnimations({ subtree: true })
      .filter((animation): animation is CSSTransition => animation instanceof CSSTransition)
      .map(animation => animation.transitionProperty))
    properties.forEach(property => animatedProperties.add(property))
  }
  await page.mouse.move(10, 10)
  await rail.evaluate(element => Promise.allSettled(element.getAnimations({ subtree: true })
    .map(animation => animation.finished)).then(() => undefined))
  if (session) {
    const after = await session.send('Performance.getMetrics')
    const metric = (sample: typeof after | undefined, name: string) =>
      sample?.metrics.find(item => item.name === name)?.value ?? 0
    const count = metric(after, 'LayoutCount') - metric(before, 'LayoutCount')
    const duration = metric(after, 'LayoutDuration') - metric(before, 'LayoutDuration')
    console.log(`Rail hover sweep: ${count} layouts, ${(duration * 1000).toFixed(2)} ms in layout`)
    await session.detach()
  }
  expect([...animatedProperties]).not.toEqual([])
  expect([...animatedProperties].filter(property => property === 'width' || property === 'height')).toEqual([])
})

test('message rail scrolls independently when it has too many markers to show', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 820 })
  await page.goto('/src/e2e-fixtures/index.html?long&many-prompts', { waitUntil: 'domcontentloaded' })
  await page.evaluate(() => import('/src/e2e-fixtures/chat-column-alignment.tsx'))

  const rail = page.getByRole('navigation', { name: 'Chat message navigation' })
  const markers = rail.getByRole('button')
  const scroll = rail.locator('.chat-message-rail-scroll')
  const transcript = page.locator('[data-conversation-scroll]')
  await expect(markers).toHaveCount(61)
  await expect.poll(() => scroll.evaluate(element => element.offsetWidth - element.clientWidth)).toBeGreaterThan(0)
  await expect(markers.last()).not.toBeInViewport()
  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/chat-message-rail-scrollbar.png') })

  const transcriptTop = await transcript.evaluate(element => element.scrollTop)
  await scroll.hover()
  await page.mouse.wheel(0, 1200)
  await expect(markers.last()).toBeInViewport({ ratio: 1 })
  expect(await transcript.evaluate(element => element.scrollTop)).toBe(transcriptTop)
})

test('message rail waits for the pointer to settle before opening each preview', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 820 })
  await page.goto('/src/e2e-fixtures/index.html?long', { waitUntil: 'domcontentloaded' })
  await page.evaluate(() => import('/src/e2e-fixtures/chat-column-alignment.tsx'))

  const rail = page.getByRole('navigation', { name: 'Chat message navigation' })
  const ticks = rail.getByRole('button')
  await expect(ticks).toHaveCount(8)
  const centers = await ticks.evaluateAll(buttons => buttons.map(button => {
    const { x, y, width, height } = button.getBoundingClientRect()
    return { x: x + width / 2, y: y + height / 2 }
  }))
  const preview = page.locator('[data-slot="tooltip-content"][data-state$="open"]')
  const time = Date.now()
  await page.clock.install({ time })
  await page.clock.pauseAt(time + 1_000)

  const first = centers[0]!
  await page.mouse.move(first.x, first.y)
  await page.clock.runFor(500)
  await expect(preview).toContainText(/^Prompt 1:/)

  // Model a slow sweep at 128px/s using the 16px spacing of the markers.
  for (const { x, y } of centers.slice(1, 5)) {
    await page.mouse.move(x, y)
    await page.clock.runFor(125)
    await expect(preview).toHaveCount(0)
  }

  await page.clock.runFor(500)
  await expect(preview).toContainText(/^Prompt 4:/)
})

test('message rail previews user prompts and jumps across virtualized history', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 820 })
  await page.goto('/src/e2e-fixtures/index.html?long', { waitUntil: 'domcontentloaded' })
  await page.evaluate(() => import('/src/e2e-fixtures/chat-column-alignment.tsx'))

  const rail = page.getByRole('navigation', { name: 'Chat message navigation' })
  const ticks = rail.getByRole('button')
  await expect(ticks).toHaveCount(8)
  const pageCenter = page.viewportSize()!.height / 2
  const firstTick = (await ticks.first().boundingBox())!
  const lastTick = (await ticks.last().boundingBox())!
  expect(firstTick.height).toBe(16)
  expect((await ticks.first().locator('span').boundingBox())!.height).toBeCloseTo(4.8)
  expect(Math.abs((firstTick.y + lastTick.y + lastTick.height) / 2 - pageCenter)).toBeLessThan(1)
  const target = rail.getByRole('button', { name: /^Message 2:/ })
  const userMessage = page.locator('[data-conversation-scroll]').getByText(/^Prompt 2:/)
  await expect(userMessage).toHaveCount(0)
  const tickWidths = () => ticks.locator('span').evaluateAll(lines =>
    lines.map(line => `${Math.round(line.getBoundingClientRect().width)}px`),
  )
  const messageFontSize = await page.locator('[data-conversation-scroll]').getByText('A right aligned user message').evaluate(element => getComputedStyle(element).fontSize)
  const restingWidth = '72px'
  const tailWidth = '77px'
  const outerWidth = '83px'
  const innerWidth = '96px'
  const activeWidth = '126px'
  const restingWidths = Array(8).fill(restingWidth)
  await expect.poll(tickWidths).toEqual(restingWidths)

  await rail.getByRole('button', { name: /^Message 4:/ }).hover()
  await expect.poll(tickWidths).toEqual([
    restingWidth, tailWidth, outerWidth, innerWidth, activeWidth, innerWidth, outerWidth, tailWidth,
  ])
  await expect(page.locator('[data-slot="tooltip-content"] > span').first()).toHaveText(/^Prompt 4:/)
  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/chat-message-rail-wave.png') })

  await target.hover()
  await expect.poll(tickWidths).toEqual([
    outerWidth, innerWidth, activeWidth, innerWidth, outerWidth, tailWidth, restingWidth, restingWidth,
  ])
  const preview = page.locator('[data-slot="tooltip-content"] > span').first()
  await expect(preview).toHaveText(/^Prompt 2:/)
  await expect(preview).toHaveCSS('font-size', messageFontSize)
  await expect(preview).toHaveCSS('text-overflow', 'ellipsis')
  expect(await preview.evaluate(element => element.scrollWidth > element.clientWidth)).toBe(true)
  await page.mouse.move(10, 10)
  await expect.poll(tickWidths).toEqual(restingWidths)

  await target.click()
  await expect(userMessage).toBeInViewport({ ratio: 1 })
  await page.mouse.move(10, 10)
  await ticks.last().press('Tab')
  await ticks.last().focus()
  await expect.poll(tickWidths).toEqual([
    restingWidth, restingWidth, restingWidth, restingWidth, tailWidth, outerWidth, innerWidth, activeWidth,
  ])
  await ticks.last().press('Enter')
  await expect(page.locator('[data-conversation-scroll]').getByText('A right aligned user message')).toBeInViewport()
})

test('streamed wide Markdown stays within the mobile chat column', async ({ page }) => {
  await page.setViewportSize({ width: 393, height: 851 })
  await page.goto('/src/e2e-fixtures/index.html?overflow', { waitUntil: 'domcontentloaded' })
  await page.evaluate(() => import('/src/e2e-fixtures/chat-column-alignment.tsx'))
  await page.getByRole('button', { name: 'Stream wide content' }).click()
  const content = page.locator('[data-message-from="assistant"] [data-message-from="assistant"]').first()
  await expect(content.locator('table')).toBeVisible()
  const column = page.getByTestId('fixture-composer-column')
  const columnBox = (await column.boundingBox())!
  const contentBox = (await content.boundingBox())!
  expect(contentBox.x + contentBox.width).toBeLessThanOrEqual(columnBox.x + columnBox.width + 1)
  const transcript = page.locator('.chat-conversation-viewport .overflow-y-auto').first()
  await expect.poll(() => transcript.evaluate((element) => element.scrollWidth - element.clientWidth)).toBeLessThanOrEqual(1)
  await expect.poll(() => page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth)).toBeLessThanOrEqual(1)
  await expect.poll(() => content.evaluate((element) => {
    const bounds = element.getBoundingClientRect()
    return Array.from(element.querySelectorAll('*')).filter((child) => {
      const rect = child.getBoundingClientRect()
      // Children inside a horizontal scroll area may extend beyond its bounds.
      const scroller = child.closest('.overflow-x-auto')
      return !scroller && (rect.right > bounds.right + 1 || rect.left < bounds.left - 1)
    }).map((child) => child.tagName + ':' + child.className)
  })).toEqual([])
  const tableScroller = content.locator('table').locator('..')
  await expect.poll(() => tableScroller.evaluate((element) => element.scrollWidth > element.clientWidth)).toBe(true)
  const codeScroller = content.locator('code.whitespace-pre').locator('..')
  await expect.poll(() => codeScroller.evaluate((element) => element.scrollWidth > element.clientWidth)).toBe(true)
})


for (const { width, reloaded } of [{ width: 320, reloaded: true }, { width: 393, reloaded: false }]) {
  test(`mobile message menus stay clear of wrapping text at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 620 })
    await page.goto(`/src/e2e-fixtures/index.html?longMessages${reloaded ? '&reloaded' : ''}`, { waitUntil: 'domcontentloaded' })
    await page.evaluate(() => import('/src/e2e-fixtures/chat-column-alignment.tsx'))
    for (const role of ['assistant', 'user'] as const) {
      const message = page.locator(`[data-message-from="${role}"]`).first()
      const content = message.locator(`[data-message-from="${role}"]`)
      const actions = message.getByRole('button', { name: 'Message actions' })
      await expect(content).toBeVisible()
      await expect(actions).toBeVisible()
      const bubble = (await content.boundingBox())!
      const menu = (await actions.boundingBox())!
      const lines = await content.evaluate(element => {
        const range = document.createRange()
        const walker = document.createTreeWalker(element, NodeFilter.SHOW_TEXT)
        const rects = []
        while (walker.nextNode()) {
          range.selectNodeContents(walker.currentNode)
          rects.push(...Array.from(range.getClientRects(), ({ left, right, top }) => ({ left, right, top })))
        }
        return rects
      })
      expect(new Set(lines.map(line => line.top)).size).toBeGreaterThan(1)
      for (const line of lines) {
        expect(line.left).toBeGreaterThanOrEqual(bubble.x - 1)
        expect(line.right).toBeLessThanOrEqual(bubble.x + bubble.width + 1)
        expect(line.right).toBeLessThanOrEqual(menu.x)
      }
      expect(menu.x).toBeGreaterThanOrEqual(0)
      expect(menu.x + menu.width).toBeLessThanOrEqual(width)
      expect(menu.y).toBeGreaterThan(bubble.y)
      if (role === 'assistant') expect(bubble.x + bubble.width).toBeLessThanOrEqual(menu.x)
      else {
        expect(menu.x + menu.width).toBeCloseTo(bubble.x + bubble.width, 0)
        expect(bubble.y + bubble.height - menu.y - menu.height).toBeCloseTo(2.67, 1)
      }
      await actions.click()
      const copyItem = page.getByRole('menuitem', { name: 'Copy message' })
      await expect(copyItem).toBeVisible()
      await page.keyboard.press('Escape')
      await expect(copyItem).toBeHidden()
    }
    if (width === 393) {
      await page.screenshot({ animations: 'disabled', path: path.resolve(__dirname, '../../.jait/shots/mobile-chat-message-menu-corner.png') })
    }
  })
}

test('older and latest desktop user messages use the same inset hover toolbar', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 })
  await page.goto('/src/e2e-fixtures/index.html?compactActions', { waitUntil: 'domcontentloaded' })
  await page.evaluate(() => import('/src/e2e-fixtures/chat-column-alignment.tsx'))
  await expect(page.locator(MESSAGE_SELECTOR).first()).toBeVisible()
  await expect(page.locator('[data-user-message-actions]')).toHaveCount(2)

  for (const [text, hasStatus] of [['merge into main', false], ['A right aligned user message', true]] as const) {
    const bubble = page.locator(USER_BUBBLE_SELECTOR).filter({ hasText: text })
    const row = page.locator('[data-conv-key]').filter({ has: bubble })
    const toolbar = bubble.locator('[data-user-message-actions]')
    const edit = toolbar.getByRole('button', { name: 'Edit message', exact: true })
    const status = bubble.getByTestId('user-message-send-status')
    await expect(toolbar).toHaveCount(1)
    await expect(status).toHaveCount(hasStatus ? 1 : 0)
    const initialBubbleBounds = await bubble.boundingBox()
    const initialStatusBounds = hasStatus ? await status.boundingBox() : null
    await expect(toolbar).toHaveCSS('opacity', '0')
    await row.hover({ position: { x: 8, y: 8 } })
    await expect(toolbar).toHaveCSS('opacity', '0')
    await edit.focus()
    await expect(toolbar).toHaveCSS('opacity', '1')
    if (hasStatus) expect(await status.boundingBox()).toEqual(initialStatusBounds)
    await edit.blur()
    await expect(toolbar).toHaveCSS('opacity', '0')

    await bubble.hover()
    await expect(toolbar).toHaveCSS('opacity', '1')
    await expect(toolbar.getByRole('button')).toHaveCount(3)
    await expect(toolbar.getByRole('button', { name: 'Retry from this message' })).toBeVisible()
    await expect(toolbar.getByRole('button', { name: 'Copy message' })).toBeVisible()
    await expect(bubble).not.toHaveAttribute('data-slot', 'tooltip-trigger')
    const bubbleBounds = (await bubble.boundingBox())!
    const toolbarBounds = (await toolbar.boundingBox())!
    expect(bubbleBounds).toEqual(initialBubbleBounds)
    const rightInset = bubbleBounds.x + bubbleBounds.width - toolbarBounds.x - toolbarBounds.width
    const bottomInset = bubbleBounds.y + bubbleBounds.height - toolbarBounds.y - toolbarBounds.height
    expect(rightInset).toBeGreaterThan(0)
    expect(rightInset).toBeLessThanOrEqual(6)
    expect(bottomInset).toBeGreaterThan(0)
    expect(bottomInset).toBeLessThanOrEqual(6)
    // Same gap to the right edge as to the bottom edge.
    expect(Math.abs(rightInset - bottomInset)).toBeLessThanOrEqual(0.5)
    expect(toolbarBounds.x).toBeGreaterThan(bubbleBounds.x)
    expect(toolbarBounds.y).toBeGreaterThan(bubbleBounds.y)
    if (hasStatus) {
      const statusBounds = (await status.boundingBox())!
      expect(statusBounds).toEqual(initialStatusBounds)
      expect(statusBounds.x).toBeGreaterThanOrEqual(toolbarBounds.x)
      expect(statusBounds.x + statusBounds.width).toBeLessThanOrEqual(toolbarBounds.x + toolbarBounds.width)
      expect(statusBounds.y).toBeGreaterThanOrEqual(toolbarBounds.y)
      expect(statusBounds.y + statusBounds.height).toBeLessThanOrEqual(toolbarBounds.y + toolbarBounds.height)
      expect(await toolbar.evaluate((element, { x, y, width, height }) => (
        element.contains(document.elementFromPoint(x + width / 2, y + height / 2))
      ), statusBounds)).toBe(true)
      await page.screenshot({
        path: path.resolve(__dirname, '../../.jait/shots/user-message-toolbar-over-delivery.png'),
        clip: { x: bubbleBounds.x + bubbleBounds.width - 292, y: bubbleBounds.y - 16, width: 308, height: 117 },
      })
    }

    const bounds = (await edit.boundingBox())!
    const x = bounds.x + bounds.width / 2
    const y = bounds.y + bounds.height - 2
    await page.mouse.move(x, y, { steps: 20 })
    await expect.poll(() => edit.evaluate((button, point) => button.contains(document.elementFromPoint(point.x, point.y)), { x, y })).toBe(true)
    await page.mouse.click(x, y)
    const cancel = page.getByRole('button', { name: 'Cancel editing message' })
    await expect(cancel).toBeVisible()
    await cancel.click()
    await row.hover({ position: { x: 8, y: 8 } })
    await expect(toolbar).toHaveCSS('opacity', '0')
  }
})
