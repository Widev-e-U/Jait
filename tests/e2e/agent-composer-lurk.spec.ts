import path from 'node:path'
import { expect, test, type Locator } from '@playwright/test'

const shots = path.resolve(__dirname, '../../.jait/shots')

// Geometry of the addressed agent against the card that hides its body: the
// composer itself on a new chat, the merged composer card in a docked chat.
function lurkGeometry(composer: Locator) {
  return composer.evaluate(wrapper => {
    const lurker = wrapper.querySelector<HTMLElement>('[data-agent-lurker]')!
    const sprite = wrapper.querySelector<HTMLElement>('[data-agent-lurker-sprite]')!
    const card = wrapper.querySelector<HTMLElement>('.agent-composer-lurk-cover')!.firstElementChild as HTMLElement
    const box = (element: Element) => {
      const { top, bottom, left, right, width, height } = element.getBoundingClientRect()
      return { top, bottom, left, right, width, height }
    }
    const style = getComputedStyle(lurker)
    const spriteStyle = getComputedStyle(sprite)
    return {
      wrapper: box(wrapper),
      lurker: box(lurker),
      sprite: box(sprite),
      card: box(card),
      animation: style.animationName,
      spriteAnimation: spriteStyle.animationName,
      pointerEvents: style.pointerEvents,
    }
  })
}

// Which layer paints at a point.
function paintedLayerAt(composer: Locator, x: number, y: number) {
  return composer.evaluate((wrapper, point) => {
    const lurker = wrapper.querySelector<HTMLElement>('[data-agent-lurker]')!
    const hit = document.elementFromPoint(point.x, point.y)
    return lurker.contains(hit) ? 'agent' : wrapper.querySelector('.agent-composer-lurk-cover')!.contains(hit) ? 'composer' : 'other'
  }, { x, y })
}

for (const state of ['new', 'docked'] as const) {
  for (const width of [320, 390, 1280]) {
    test(`addressed agent lurks behind the ${state} chat composer at ${width}px`, async ({ page }) => {
      await page.setViewportSize({ width, height: 780 })
      await page.goto(`/src/e2e-fixtures/agent-composer-lurk.html${state === 'docked' ? '?docked' : ''}`)
      const composer = page.getByTestId('agent-chat-composer')
      await expect(composer.getByRole('textbox')).toBeVisible()
      if (state === 'new') await expect(page.getByRole('heading', { name: 'What do you want to ask James?' })).toBeVisible()

      // It rises from behind the card once, then stays.
      await expect.poll(async () => (await lurkGeometry(composer)).animation).toBe('agent-lurk-rise')
      await expect.poll(() => composer.locator('[data-agent-lurker]').evaluate(element => element.getAnimations().every(animation => animation.playState === 'finished'))).toBe(true)
      const { wrapper, lurker, card, pointerEvents } = await lurkGeometry(composer)
      expect(pointerEvents).toBe('auto')

      // The composer keeps the full width instead of sharing a row with the avatar.
      expect(Math.abs(card.left - wrapper.left)).toBeLessThanOrEqual(1)
      expect(Math.abs(card.right - wrapper.right)).toBeLessThanOrEqual(1)
      expect(card.right).toBeLessThanOrEqual(width)

      // The upper 60% of the creature box (eyes and paws) peeks over the card's
      // left side; its empty top 12% may overhang, its head may not.
      expect(lurker.width).toBe(width < 640 ? 40 : 48)
      expect(card.top - lurker.top).toBeCloseTo(lurker.height * 0.6, 0)
      expect(lurker.top + lurker.height * 0.12).toBeGreaterThanOrEqual(wrapper.top - 0.5)
      expect(lurker.left - card.left).toBeCloseTo(20, 0)

      // The eyes paint over the page and are clickable; the lower body stays behind the card.
      const x = lurker.left + lurker.width / 2
      expect(await paintedLayerAt(composer, x, lurker.top + lurker.height * 0.46)).toBe('agent')
      expect(await paintedLayerAt(composer, x, card.top + lurker.height * 0.2)).toBe('composer')

      if (width !== 320) {
        const name = `agent-composer-lurk-${state}-${width}.png`
        await page.screenshot({ path: path.join(shots, name) })
      }
    })
  }
}

test('hovering the peeking agent animates it jumping up and clicking opens the right-side agent panel with threads', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 })
  await page.goto('/src/e2e-fixtures/agent-composer-lurk.html?docked&todos')
  const composer = page.getByTestId('agent-chat-composer')
  const lurker = composer.getByRole('button', { name: 'Open James panel' })
  await expect(lurker).toBeVisible()
  await expect.poll(() => lurker.evaluate(element => element.getAnimations().every(animation => animation.playState === 'finished'))).toBe(true)

  const before = await lurkGeometry(composer)
  const hoverX = before.lurker.left + before.lurker.width / 2
  const hoverY = before.lurker.top + before.lurker.height * 0.35

  // Hovering triggers the jump-up animation and raises the creature noticeably.
  await page.mouse.move(hoverX, hoverY)
  await expect.poll(async () => (await lurkGeometry(composer)).spriteAnimation).toBe('agent-lurk-jump')
  await expect.poll(async () => before.sprite.top - (await lurkGeometry(composer)).sprite.top).toBeGreaterThan(8)
  await page.screenshot({ path: path.join(shots, 'agent-composer-lurk-hover.png') })

  // Clicking opens the right-side Agent details panel reusing AgentsPage components.
  await page.mouse.click(hoverX, hoverY)
  const panel = page.getByRole('complementary', { name: 'Agent details' })
  await expect(panel).toBeVisible()
  await expect(composer.getByRole('button', { name: 'Close James panel' })).toHaveAttribute('aria-expanded', 'true')

  // The panel sits on the right side beside the chat, defaulting to Tasks & runs
  // with both Current runs and Run history visible so past threads are easy to inspect.
  const panelBox = (await panel.boundingBox())!
  expect(panelBox.x).toBeGreaterThanOrEqual(600)
  await expect(panel.getByRole('heading', { name: 'James', exact: true })).toBeVisible()
  await expect(panel.getByRole('button', { name: 'Tasks & runs', exact: true })).toHaveAttribute('aria-pressed', 'true')
  await expect(panel.getByRole('button', { name: 'Chat', exact: true })).toHaveCount(0)
  await expect(panel.getByRole('heading', { name: 'Current runs', exact: true })).toBeVisible()
  await expect(panel.getByRole('button', { name: /Release readiness/ })).toBeVisible()
  await expect(panel.getByRole('button', { name: /Audit the notification deck/ })).toBeVisible()
  await expect(panel.getByRole('button', { name: /Check the local deploy proof/ })).toBeVisible()
  await page.screenshot({ path: path.join(shots, 'agent-composer-lurk-panel-desktop.png') })

  // Clicking a thread in the threads list opens that thread.
  await panel.getByRole('button', { name: /Audit the notification deck/ }).click()
  const opened = await page.evaluate(() => (window as unknown as { __openedAgentThread?: string }).__openedAgentThread)
  expect(opened).toBe('fixture-thread-2')

  await expect(panel.getByRole("button", { name: /^(Skills|Tools)$/ })).toHaveCount(0)
  await panel.getByRole('button', { name: 'Profile', exact: true }).click()
  await expect(panel.getByRole('heading', { name: 'Profile', exact: true })).toBeVisible()

  // Closing via Close button dismisses the right-side panel.
  await panel.getByRole('button', { name: 'Close', exact: true }).click()
  await expect(panel).toHaveCount(0)
})

test('mobile view opens the agent panel full-width with a clear Close action', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  await page.goto('/src/e2e-fixtures/agent-composer-lurk.html?docked&todos')
  const composer = page.getByTestId('agent-chat-composer')
  const lurker = composer.getByRole('button', { name: 'Open James panel' })
  await expect(lurker).toBeVisible()
  await expect.poll(() => lurker.evaluate(element => element.getAnimations().every(animation => animation.playState === 'finished'))).toBe(true)

  await lurker.click({ position: { x: 20, y: 12 } })
  const panel = page.getByRole('complementary', { name: 'Agent details' })
  await expect(panel).toBeVisible()
  await expect(panel.getByRole('button', { name: /Audit the notification deck/ })).toBeVisible()
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(390)
  await page.screenshot({ path: path.join(shots, 'agent-composer-lurk-panel-mobile.png') })

  await page.keyboard.press('Escape')
  await expect(panel).toHaveCount(0)
})

test('a working agent keeps lurking without the covered badge', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 780 })
  await page.goto('/src/e2e-fixtures/agent-composer-lurk.html?docked&running')
  const creature = page.getByTestId('agent-chat-composer').locator('[data-agent-lurker] svg.agent-creature')
  await expect(creature).toHaveClass(/agent-creature-working/)
  await expect(creature.locator('.agent-creature-body')).toHaveCSS('animation-name', 'agent-work')
  await expect(creature.locator('[data-agent-state="running"]')).toHaveCount(0)
})

test('the agent settles immediately with reduced motion', async ({ page }) => {
  await page.emulateMedia({ reducedMotion: 'reduce' })
  await page.setViewportSize({ width: 390, height: 780 })
  await page.goto('/src/e2e-fixtures/agent-composer-lurk.html')
  const lurker = page.getByTestId('agent-chat-composer').locator('[data-agent-lurker]')
  await expect(lurker).toHaveCSS('animation-name', 'none')
  await expect(lurker).toHaveCSS('transform', 'none')
  await expect(lurker.locator('.agent-creature-body')).toHaveCSS('animation-name', 'none')
})

test('a chat without an addressed agent keeps the plain composer', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 780 })
  await page.goto('/src/e2e-fixtures/agent-composer-lurk.html?docked&agent=none')
  await expect(page.getByTestId('chat-composer').getByRole('textbox')).toBeVisible()
  await expect(page.getByTestId('agent-chat-composer')).toHaveCount(0)
  await expect(page.locator('[data-agent-lurker]')).toHaveCount(0)
})
