import { resolve } from 'node:path'
import { expect, test, type Locator, type Page } from '@playwright/test'

test('Muse shows its session allowance in the chat usage badge', async ({ page }) => {
  await page.setViewportSize({ width: 1100, height: 844 })
  await page.route(/\/api\/providers(?:\?|$)/, route => route.fulfill({ json: {
    providers: [{ id: 'muse-1', providerType: 'muse-code', name: 'Muse Code', available: true, modes: ['full-access'], nodeId: 'gateway' }], remoteProviders: [],
  } }))
  await page.route('**/api/providers/*/models*', route => route.fulfill({ json: { models: [{ id: 'first', name: 'Muse model', isDefault: true }] } }))
  await page.route('**/api/provider-usage/summary*', route => route.fulfill({ json: {
    profiles: [{ id: 'muse-1', providerType: 'muse-code', quotas: [
      { rateLimitType: 'window', utilization: 0.42, windowDurationMins: null },
      { rateLimitType: 'seven_day', utilization: 0.63, windowDurationMins: 10_080 },
    ] }],
  } }))
  await page.route('**/api/auth/refresh', route => route.fulfill({ json: { access_token: 'footer-fixture-token' } }))
  await page.route('**/api/auth/me', route => route.fulfill({ json: { id: 'fixture', username: 'fixture' } }))
  await page.route('**/api/settings', route => route.fulfill({ json: {} }))

  await page.goto('/src/e2e-fixtures/index.html?provider=muse-1')
  await page.evaluate(() => import('/src/e2e-fixtures/chat-footer-controls.tsx'))
  const usage = page.getByTestId('panel-footer').getByRole('button', { name: 'Provider usage: session 42% weekly 63%' })
  await expect(usage).toContainText('S 42%')
  await expect(usage).toContainText('W 63%')

  for (const width of [390, 320]) {
    await page.setViewportSize({ width, height: 844 })
    await page.goto('/src/e2e-fixtures/index.html?provider=muse-1&mobile')
    await page.evaluate(() => import('/src/e2e-fixtures/chat-footer-controls.tsx'))
    await expect(page.getByRole('button', { name: 'Provider usage: session 42% weekly 63%' })).toBeVisible()
  }
})

test('panel footer shows account usage and the composer offers an independent desktop reasoning select', async ({ page }) => {
  await page.setViewportSize({ width: 1100, height: 844 })
  await page.route(/\/api\/providers(?:\?|$)/, route => route.fulfill({ json: {
    providers: [{ id: 'codex-1', providerType: 'codex', name: 'Codex Personal', available: true, modes: ['full-access'], nodeId: 'gateway' }], remoteProviders: [],
  } }))
  await page.route('**/api/providers/*/models*', route => route.fulfill({ json: { models: [
    { id: 'first', name: 'First model', isDefault: true, supportedReasoningEfforts: [{ reasoningEffort: 'medium' }, { reasoningEffort: 'ultra' }] },
  ] } }))
  const quota = (accountId: string, rateLimitType: string, utilization: number) => ({ accountId, providerType: 'codex', rateLimitType, utilization, updatedAt: '2026-01-01T00:00:00Z', models: [], credits: null })
  await page.route('**/api/provider-usage/summary*', route => route.fulfill({ json: { generatedAt: '2026-01-01T00:00:00Z', profiles: [
    { id: 'other', providerType: 'codex', providerLabel: 'Codex', profileLabel: 'Other', locationLabel: 'Gateway', error: null, quotas: [quota('other', 'five_hour', 0.99)] },
    { id: 'codex-1', providerType: 'codex', providerLabel: 'Codex', profileLabel: 'Personal', locationLabel: 'Gateway', error: null, quotas: [quota('codex-1', 'five_hour', 0.1), quota('codex-1', 'seven_day', 0.3)] },
  ] } }))
  await page.route('**/api/auth/refresh', route => route.fulfill({ json: { access_token: 'footer-fixture-token' } }))
  await page.route('**/api/auth/me', route => route.fulfill({ json: { id: 'fixture', username: 'fixture' } }))
  await page.route('**/api/settings', route => route.fulfill({ json: {} }))
  await page.goto('/src/e2e-fixtures/index.html')
  await page.evaluate(() => import('/src/e2e-fixtures/chat-footer-controls.tsx'))

  const usage = page.getByLabel('Provider usage: session 10% weekly 30%', { exact: true })
  await expect(usage).toBeVisible()
  await expect(usage).toContainText('D 10%')
  await expect(usage).toContainText('W 30%')
  const effort = page.getByRole('combobox', { name: 'Reasoning effort' })
  await expect(effort).toBeVisible()
  await expect(effort).toHaveText('Default')
  await expect(effort.locator('svg.lucide-brain')).toHaveCount(1)
  await effort.click()
  await page.getByRole('option', { name: 'Ultra' }).click()
  await expect(effort).toHaveText('Ultra')
  // The selector row scrolls horizontally; leave room for focus indicators on
  // every side and keep the keyboard ring inside the selected control.
  const ringClearance = await effort.evaluate(element => {
    const row = element.closest('.overflow-x-auto')!
    const control = element.getBoundingClientRect()
    const bounds = row.getBoundingClientRect()
    return { top: control.top - bounds.top, bottom: bounds.bottom - control.bottom }
  })
  expect(ringClearance.top).toBeGreaterThanOrEqual(4)
  expect(ringClearance.bottom).toBeGreaterThanOrEqual(4)
  await effort.focus()
  await page.keyboard.press('Tab')
  await page.keyboard.press('Shift+Tab')
  await expect(effort).toBeFocused()
  expect(await effort.evaluate(element => getComputedStyle(element).getPropertyValue('--tw-ring-inset').trim())).toBe('inset')
  expect(await page.getByTestId('chat-composer').evaluate(element => getComputedStyle(element).getPropertyValue('--tw-ring-inset').trim())).toBe('inset')
  await expect(page.getByRole('button', { name: /^Provider Codex/ })).toBeVisible()

  await expect(page.getByTestId('composer').getByLabel('Provider usage: session 10% weekly 30%')).toHaveCount(0)
  await expect(page.getByTestId('panel-footer').getByLabel('Provider usage: session 10% weekly 30%')).toBeVisible()
  await page.getByTestId('panel').evaluate(element => { element.style.width = '260px' })
  await expect(usage).toBeVisible()
})


async function mockMobileProvider(page: Page) {
  await page.route(/\/api\/providers(?:\?|$)/, route => route.fulfill({ json: {
    providers: [{ id: 'codex-1', providerType: 'codex', name: 'Codex Personal', available: true, modes: ['full-access', 'supervised'], nodeId: 'gateway' }], remoteProviders: [],
  } }))
  await page.route('**/api/providers/*/models*', route => route.fulfill({ json: { models: [
    { id: 'first', name: 'First model', isDefault: true, supportedReasoningEfforts: [{ reasoningEffort: 'medium' }, { reasoningEffort: 'ultra' }] },
  ] } }))
  await page.route('**/api/auth/refresh', route => route.fulfill({ json: { access_token: 'footer-fixture-token' } }))
  await page.route('**/api/auth/me', route => route.fulfill({ json: { id: 'fixture', username: 'fixture' } }))
  await page.route('**/api/settings', route => route.fulfill({ json: {} }))
}

test('mobile reasoning selector renders its selected value once', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  await mockMobileProvider(page)
  await page.goto('/src/e2e-fixtures/index.html')
  await page.evaluate(() => import('/src/e2e-fixtures/chat-footer-controls.tsx'))

  const effort = page.getByRole('combobox', { name: 'Reasoning effort' })
  await expect(effort).toHaveCount(1)
  await expect(effort).toHaveText('Default')
  await expect(effort.locator('svg.lucide-brain')).toHaveCount(1)
  await effort.click()
  await page.getByRole('option', { name: 'Ultra' }).click()
  await expect(effort).toHaveText('Ultra')
})

async function expectCenteredIcon(button: Locator) {
  const offset = await button.evaluate(trigger => {
    const target = trigger.getBoundingClientRect()
    const icon = trigger.querySelector('svg')!.getBoundingClientRect()
    return {
      x: icon.x + icon.width / 2 - (target.x + target.width / 2),
      y: icon.y + icon.height / 2 - (target.y + target.height / 2),
    }
  })
  expect(offset).toEqual({ x: 0, y: 0 })
}

test('Chat actions stays centered on desktop with mouse and keyboard', async ({ page }) => {
  await page.setViewportSize({ width: 1100, height: 844 })
  await mockMobileProvider(page)
  await page.goto('/src/e2e-fixtures/index.html?actions')
  await page.evaluate(() => import('/src/e2e-fixtures/chat-footer-controls.tsx'))
  const menu = page.getByRole('button', { name: 'Chat actions' })
  await menu.hover()
  await expectCenteredIcon(menu)
  for (const open of [() => menu.click(), () => menu.press('Enter')]) {
    await open()
    await expect(page.getByRole('menuitem', { name: 'Review run' })).toBeVisible()
    await expectCenteredIcon(menu)
    await page.keyboard.press('Escape')
    await expect(menu).toBeFocused()
    await expectCenteredIcon(menu)
  }
})

test.describe('mobile chat spacing', () => {
  test.use({ hasTouch: true, reducedMotion: 'reduce' })

  test('places Reasoning before Access mode in the mobile composer', async ({ page }) => {
    await page.setViewportSize({ width: 390, height: 844 })
    await mockMobileProvider(page)
    await page.goto('/src/e2e-fixtures/index.html?mobile')
    await page.evaluate(() => import('/src/e2e-fixtures/chat-footer-controls.tsx'))

    const composer = page.getByTestId('chat-composer')
    const effort = composer.getByRole('combobox', { name: 'Reasoning effort' })
    const access = composer.getByRole('button', { name: 'Runtime: Full access' })
    await expect(effort).toBeVisible()
    await expect(access).toBeVisible()
    await expect.poll(async () => (await effort.boundingBox())!.x).toBeLessThan((await access.boundingBox())!.x)
  })

  function iconRightEdge(icon: SVGSVGElement) {
    const bounds = icon.getBBox()
    const matrix = icon.getScreenCTM()!
    const halfStroke = Number.parseFloat(getComputedStyle(icon).strokeWidth) / 2
    return matrix.e + (bounds.x + bounds.width + halfStroke) * matrix.a
  }

  for (const primary of ['Send message', 'Stop generating']) {
    test(`matches Chat actions to the original attachment and voice gap before ${primary}`, async ({ page }) => {
      await page.setViewportSize({ width: 390, height: 844 })
      await mockMobileProvider(page)
      await page.goto(`/src/e2e-fixtures/index.html?mobile&actions&toggle-voice${primary === 'Send message' ? '&idle' : ''}`)
      await page.evaluate(() => import('/src/e2e-fixtures/chat-footer-controls.tsx'))
      const composer = page.getByTestId('chat-composer')
      const menu = composer.getByRole('button', { name: 'Chat actions' })
      await expect(menu).toBeVisible()
      await expect(composer.locator('.composer-mobile-selectors button:has(svg.lucide-chevron-down)')).toHaveCount(4)
      if (process.env.JAIT_COMPOSER_SCREENSHOT && primary === 'Send message') {
        await page.evaluate(() => document.documentElement.classList.add('dark'))
        // Leave room above the composer for the menu, as in a conversation.
        await page.getByTestId('panel').evaluate(panel => { panel.style.paddingTop = '140px' })
      }

      for (const [width, voice] of [[390, true], [320, true], [320, false]] as const) {
        await page.setViewportSize({ width, height: 844 })
        if (!voice) await page.getByRole('button', { name: 'Hide microphone' }).click()
        const icons = composer.locator('svg:is(.lucide-paperclip, .lucide-mic, .lucide-ellipsis)')
        await expect(icons).toHaveCount(voice ? 3 : 2)
        const expectStandardIcons = async () => {
          const sizes = await icons.evaluateAll(elements => elements.map(icon => {
            const { width, height } = icon.getBoundingClientRect()
            return [width, height]
          }))
          expect(sizes).toEqual(Array(voice ? 3 : 2).fill([16, 16]))
        }
        await menu.tap()
        await expect(page.getByRole('menuitem', { name: 'Review run' })).toBeVisible()
        if (process.env.JAIT_COMPOSER_SCREENSHOT && primary === 'Send message' && width === 390) {
          const panel = (await composer.boundingBox())!
          const top = (await page.getByRole('menu').boundingBox())!.y - 12
          await page.screenshot({
            path: resolve(__dirname, '../../.jait/shots/composer-actions-open.png'),
            clip: { x: 0, y: top, width, height: panel.y + panel.height - top },
          })
        }
        await expectStandardIcons()
        await expectCenteredIcon(menu)
        await page.keyboard.press('Escape')
        await expect(menu).toBeFocused()
        await expectStandardIcons()
        await expectCenteredIcon(menu)

        const edges = await icons.evaluateAll(svgs => svgs.map(element => {
          const svg = element as SVGSVGElement
          const box = svg.getBBox()
          const matrix = svg.getScreenCTM()!
          const stroke = parseFloat(getComputedStyle(svg).strokeWidth) / 2
          const target = svg.closest('button')!.getBoundingClientRect()
          return {
            left: matrix.e + (box.x - stroke) * matrix.a,
            right: matrix.e + (box.x + box.width + stroke) * matrix.a,
            target,
          }
        }))
        const button = (await composer.getByRole('button', { name: primary }).boundingBox())!
        const gaps = edges.map(({ right, target }, i) => {
          expect(target.height).toBeGreaterThanOrEqual(44)
          expect(target.width).toBeGreaterThanOrEqual(34)
          expect(target.y).toBeCloseTo(button.y, 0)
          expect(target.right).toBeLessThanOrEqual(edges[i + 1]?.target.left ?? button.x)
          return (edges[i + 1]?.left ?? button.x) - right
        })
        // The original paperclip and microphone were 22.56 CSS pixels apart.
        // Equal gaps alone would also pass if the whole group were spread out.
        for (const gap of gaps) expect(Math.abs(gap - 23), JSON.stringify(gaps)).toBeLessThanOrEqual(1.5)
        expect(Math.max(...gaps) - Math.min(...gaps), JSON.stringify(gaps)).toBeLessThanOrEqual(2)
      }
    })
  }

  for (const action of ['Send message', 'Stop generating']) {
    test(`centers mobile icons and preserves their spacing before ${action} with and without voice`, async ({ page }) => {
      await page.setViewportSize({ width: 390, height: 844 })
      await mockMobileProvider(page)
      const fixture = `/src/e2e-fixtures/index.html?mobile&toggle-voice${action === 'Send message' ? '&idle' : ''}`
      const composer = page.getByTestId('chat-composer')
      const mic = composer.getByRole('button', { name: 'Voice input' })
      const attach = composer.getByRole('button', { name: 'Attach files' })
      const primary = composer.getByRole('button', { name: action })

      await page.goto(fixture)
      await page.evaluate(() => import('/src/e2e-fixtures/chat-footer-controls.tsx'))
      await expect(mic).toBeVisible()
      const micBox = (await mic.boundingBox())!
      const primaryWithMic = (await primary.boundingBox())!
      await expectCenteredIcon(attach)
      await expectCenteredIcon(mic)
      const attachWithMic = (await attach.boundingBox())!
      const selectors = await composer.locator('button:has(svg.lucide-chevron-down)').evaluateAll(
        buttons => buttons.slice(0, 2).map(button => button.getBoundingClientRect()),
      )
      const selectorSpacing = selectors[1].left - selectors[0].right
      expect(micBox.x - attachWithMic.x - attachWithMic.width).toBeCloseTo(selectorSpacing, 0)
      expect(micBox.x + micBox.width / 2 - attachWithMic.x - attachWithMic.width / 2).toBeCloseTo(35, 0)
      expect(primaryWithMic.x - micBox.x - micBox.width / 2).toBeCloseTo(27, 0)

      await page.getByRole('button', { name: 'Hide microphone' }).click()
      await expect(attach).toBeVisible()
      await expect(mic).toHaveCount(0)
      const attachBox = (await attach.boundingBox())!
      const primaryWithoutMic = (await primary.boundingBox())!
      await expectCenteredIcon(attach)
      expect(primaryWithoutMic.x).toBeCloseTo(primaryWithMic.x, 0)
      expect(primaryWithoutMic.x - attachBox.x - attachBox.width / 2).toBeCloseTo(29, 0)
    })
  }

  test('keeps dictation waveform inline and pushes attach left over selectors on mobile', async ({ page }) => {
    await page.setViewportSize({ width: 384, height: 844 })
    await mockMobileProvider(page)
    await page.goto('/src/e2e-fixtures/index.html?mobile&idle&dictation')
    await page.evaluate(() => import('/src/e2e-fixtures/chat-footer-controls.tsx'))

    const composer = page.getByTestId('chat-composer')
    const attach = composer.getByRole('button', { name: 'Attach files' })
    const mic = composer.getByRole('button', { name: 'Voice input' })
    const send = composer.getByRole('button', { name: 'Send message' })
    const finish = composer.getByRole('button', { name: 'Finish dictation' })
    const dictationSend = composer.getByRole('button', { name: 'Stop recording and send' })
    const selectors = composer.locator('button:has(svg.lucide-chevron-down)')
    const shots = process.env.JAIT_DICTATION_SCREENSHOT === '1' ? resolve(__dirname, '../../.jait/shots') : undefined

    await expect(mic).toBeVisible()
    await expect(selectors).toHaveCount(4)
    if (shots) await page.evaluate(() => document.documentElement.classList.add('dark'))
    const composerIdle = (await composer.boundingBox())!
    const idle = [(await attach.boundingBox())!, (await mic.boundingBox())!, (await send.boundingBox())!]
    const lastSelectorIdle = (await selectors.last().boundingBox())!
    const micIcon = (await mic.locator('svg').boundingBox())!
    expect(micIcon.x + micIcon.width / 2).toBeCloseTo(idle[1].x + idle[1].width / 2, 0)
    expect(micIcon.y + micIcon.height / 2).toBeCloseTo(idle[1].y + idle[1].height / 2, 0)
    const afterMic = idle[2].x - await mic.locator('svg').evaluate(iconRightEdge)

    if (shots) await composer.screenshot({ path: resolve(shots, 'composer-spacing-idle-mobile.png') })
    await mic.click()
    await expect(finish).toBeVisible()
    await expect(dictationSend).toBeEnabled()
    const composerActive = (await composer.boundingBox())!
    const active = [(await attach.boundingBox())!, (await finish.boundingBox())!, (await dictationSend.boundingBox())!]
    expect(composerActive.height).toBeCloseTo(composerIdle.height, 0)
    // Finish dictation and Send keep their idle slots; Attach shifts left in the same row.
    expect(active[1].x).toBeCloseTo(idle[1].x, 0)
    expect(active[1].width).toBeCloseTo(idle[1].width, 0)
    expect(active[2].x).toBeCloseTo(idle[2].x, 0)
    expect(active[2].width).toBeCloseTo(idle[2].width, 0)
    expect(active[0].y).toBeCloseTo(idle[0].y, 0)
    expect(active[0].x).toBeLessThan(idle[0].x)
    expect(active[0].x).toBeLessThan(lastSelectorIdle.x + lastSelectorIdle.width)

    const meter = composer.getByTestId('composer-inline-voice-meter')
    await expect(meter).toBeVisible()
    const meterBox = (await meter.boundingBox())!
    const attachCenterY = active[0].y + active[0].height / 2
    const meterCenterY = meterBox.y + meterBox.height / 2
    expect(Math.abs(meterCenterY - attachCenterY)).toBeLessThanOrEqual(2)
    expect(meterBox.height).toBeGreaterThanOrEqual(24)
    expect(meterBox.x).toBeGreaterThanOrEqual(active[0].x + active[0].width - 1)
    expect(meterBox.x + meterBox.width).toBeLessThanOrEqual(active[1].x + 1)
    const afterFinish = active[2].x - await finish.locator('svg').evaluate(iconRightEdge)
    expect(Math.abs(afterFinish - afterMic)).toBeLessThanOrEqual(2)
    if (shots) {
      await page.mouse.move(0, 0)
      await composer.screenshot({ path: resolve(shots, 'composer-spacing-dictating-mobile.png') })
    }
    for (const width of [320, 360, 390]) {
      await page.setViewportSize({ width, height: 844 })
      const [box, attachBox, meterBounds, finishBox, sendBox] = await Promise.all([
        composer.boundingBox(),
        attach.boundingBox(),
        meter.boundingBox(),
        finish.boundingBox(),
        dictationSend.boundingBox(),
      ])
      expect(sendBox!.x + sendBox!.width).toBeLessThanOrEqual(box!.x + box!.width)
      expect(attachBox!.x).toBeGreaterThanOrEqual(box!.x)
      expect(attachBox!.y).toBeCloseTo(finishBox!.y, 0)
      expect(Math.abs((meterBounds!.y + meterBounds!.height / 2) - (attachBox!.y + attachBox!.height / 2))).toBeLessThanOrEqual(2)
      expect(meterBounds!.width).toBeGreaterThanOrEqual(80)
      expect(meterBounds!.x).toBeGreaterThanOrEqual(attachBox!.x + attachBox!.width - 1)
      expect(meterBounds!.x + meterBounds!.width).toBeLessThanOrEqual(finishBox!.x + 1)
    }
    await page.setViewportSize({ width: 384, height: 844 })
    await finish.click()
    await expect(mic).toBeVisible()
    expect((await attach.boundingBox())!.x).toBeCloseTo(idle[0].x, 0)
  })

  test('keeps selectors on one line with actions and a fixed gap between them', async ({ page }) => {
    await page.setViewportSize({ width: 390, height: 844 })
    await mockMobileProvider(page)
    await page.route('**/api/provider-usage/summary*', route => route.fulfill({ json: {
      profiles: [{ id: 'codex-1', quotas: [{ rateLimitType: 'seven_day', utilization: 0.01 }] }],
    } }))
    await page.goto('/src/e2e-fixtures/index.html?mobile')
    await page.evaluate(() => import('/src/e2e-fixtures/chat-footer-controls.tsx'))
    const composer = page.getByTestId('chat-composer')
    const selectors = composer.locator('button:has(svg.lucide-chevron-down)')
    await expect(selectors).toHaveCount(4)
    await expect(page.getByRole('button', { name: /Provider usage/ })).toBeVisible()
    for (const width of [320, 360, 384, 390, 430]) {
      await page.setViewportSize({ width, height: 844 })
      await composer.evaluate(el => {
        el.getBoundingClientRect()
        for (const animation of el.getAnimations({ subtree: true })) {
          if (animation.effect?.getTiming().iterations !== Infinity) animation.finish()
        }
      })
      const boxes = await selectors.evaluateAll(buttons => buttons.map(button => button.getBoundingClientRect()))
      const gaps = boxes.slice(1).map((box, i) => box.left - boxes[i].right)
      expect(Math.min(...gaps)).toBeGreaterThanOrEqual(0)
      expect(Math.max(...gaps) - Math.min(...gaps)).toBeLessThanOrEqual(1)
      // Fixed gap-px, not spread to fill the row: the gap must not grow with
      // the free width, or it changes whenever a selector is added or removed.
      for (const gap of gaps) expect(gap).toBeCloseTo(1, 0)
      const attach = (await composer.getByRole('button', { name: 'Attach files' }).boundingBox())!
      expect(boxes[3].top).toBeCloseTo(attach.y, 0)
      const overflow = await composer.locator('.overflow-x-auto').evaluate(el => el.scrollWidth - el.clientWidth)
      if (width >= 360) {
        expect(overflow).toBe(0)
        expect(boxes[3].right).toBeLessThanOrEqual(attach.x)
      } else {
        expect(overflow).toBeGreaterThan(0)
      }
      const footer = page.locator('footer')
      const items = await footer.locator('button:not([role=tab]), [role=tablist]').evaluateAll(
        elements => elements.map(element => element.getBoundingClientRect()),
      )
      expect(items).toHaveLength(4)
      const footerGaps = items.slice(1).map((box, i) => box.left - items[i].right)
      expect(Math.min(...footerGaps)).toBeGreaterThanOrEqual(0)
      expect(Math.max(...footerGaps) - Math.min(...footerGaps)).toBeLessThanOrEqual(1)
      expect(await footer.locator('.overflow-x-auto').evaluate(el => el.scrollWidth - el.clientWidth)).toBe(0)
    }
  })

  test('personal chat can scroll to the last selector without moving actions', async ({ page, browserName }) => {
    await page.setViewportSize({ width: 384, height: 844 })
    await mockMobileProvider(page)
    await page.goto('/src/e2e-fixtures/index.html?mobile&personal')
    await page.evaluate(() => import('/src/e2e-fixtures/chat-footer-controls.tsx'))
    const composer = page.getByTestId('chat-composer')
    const selectors = composer.locator('button:has(svg.lucide-chevron-down)')
    await expect(selectors).toHaveCount(5)
    const attach = composer.getByRole('button', { name: 'Attach files' })
    const row = composer.locator('.overflow-x-auto')
    // The narrower action buttons leave room for all five selectors at 384px.
    expect(await row.evaluate(el => el.scrollWidth - el.clientWidth)).toBe(0)
    await page.setViewportSize({ width: 360, height: 844 })
    expect(await row.evaluate(el => el.scrollWidth - el.clientWidth)).toBeGreaterThan(0)
    const before = (await attach.boundingBox())!
    expect((await selectors.first().boundingBox())!.y).toBeCloseTo(before.y, 0)
    if (browserName === 'chromium') {
      const cdp = await page.context().newCDPSession(page)
      const { x, y, width, height } = (await row.boundingBox())!
      for (const fraction of [0.8, 0.6, 0.4, 0.2]) {
        await cdp.send('Input.dispatchTouchEvent', {
          type: fraction === 0.8 ? 'touchStart' : 'touchMove',
          touchPoints: [{ x: x + width * fraction, y: y + height / 2 }],
        })
      }
      await cdp.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] })
    } else {
      await row.evaluate(el => { el.scrollLeft = el.scrollWidth })
    }
    await expect.poll(() => row.evaluate(el => el.scrollLeft)).toBeGreaterThan(0)
    await expect(selectors.last()).toBeInViewport({ ratio: 1 })
    const last = (await selectors.last().boundingBox())!
    expect(last.x + last.width).toBeLessThanOrEqual(before.x)
    expect(await attach.boundingBox()).toEqual(before)
  })
})

test('provider controls slide after closing the picker', async ({ page }) => {
  await page.setViewportSize({ width: 1100, height: 844 })
  await page.emulateMedia({ reducedMotion: 'no-preference' })
  await page.route(/\/api\/providers(?:\?|$)/, route => route.fulfill({ json: {
    providers: ['Personal', 'Work'].map((name, index) => ({ id: `codex-${index + 1}`, providerType: 'codex', name: `Codex ${name}`, available: true, modes: ['full-access'], nodeId: 'gateway' })), remoteProviders: [],
  } }))
  await page.route('**/api/providers/*/models*', route => route.fulfill({ json: { models: [{ id: 'first', name: 'First model', isDefault: true }] } }))
  await page.goto('/src/e2e-fixtures/index.html')
  await page.evaluate(() => import('/src/e2e-fixtures/chat-footer-controls.tsx'))
  await page.evaluate(() => {
    document.body.dataset.providerSlides = '0'
    const animate = Element.prototype.animate
    Element.prototype.animate = function (frames, options) {
      if (Array.isArray(frames) && frames[0]?.translate === '4px 0') {
        document.body.dataset.providerSlides = String(Number(document.body.dataset.providerSlides) + 1)
      }
      return animate.call(this, frames, options)
    }
  })
  await page.getByRole('button', { name: /^Provider Codex Personal/ }).click()
  const work = page.getByRole('option', { name: /Codex Work/ })
  await work.click()
  await expect(work).toHaveAttribute('aria-selected', 'true')
  await expect(page.locator('body')).toHaveAttribute('data-provider-slides', '0')
  await page.keyboard.press('Escape')
  await expect(work).toBeHidden()
  await expect(page.locator('body')).toHaveAttribute('data-provider-slides', '1')
})
