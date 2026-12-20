import path from 'node:path'
import { expect, test, type Locator } from '@playwright/test'

function wireframeWidth(wireframe: Locator) {
  return wireframe.evaluate((canvas: HTMLCanvasElement) => {
    const { width, height } = canvas
    const pixels = canvas.getContext('2d')!.getImageData(0, 0, width, height).data
    let left = width
    let right = -1
    for (let pixel = 0; pixel < width * height; pixel++) {
      if (pixels[pixel * 4 + 3] < 128) continue
      const x = pixel % width
      left = Math.min(left, x)
      right = Math.max(right, x)
    }
    return right - left + 1
  })
}

test('voice controls play one sound per mute, unmute, and hang-up', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 })
  await page.addInitScript(() => {
    const finishedSounds: boolean[] = []
    Object.assign(window, { finishedSounds })
    const createOscillator = AudioContext.prototype.createOscillator
    AudioContext.prototype.createOscillator = function () {
      const oscillator = createOscillator.call(this)
      const index = finishedSounds.push(false) - 1
      oscillator.addEventListener('ended', () => { finishedSounds[index] = true })
      return oscillator
    }
  })
  const finishedSounds = () => page.evaluate(() =>
    (window as Window & { finishedSounds: boolean[] }).finishedSounds)

  await page.goto('/src/e2e-fixtures/index.html')
  await page.evaluate(() => import('/src/e2e-fixtures/voice-controls.tsx'))
  await page.getByRole('button', { name: 'Start voice conversation' }).click()
  const panel = page.getByRole('group', { name: 'Voice conversation controls' })
  await expect(panel.getByRole('status')).toHaveText('Listening')
  expect(await finishedSounds()).toEqual([])

  await panel.getByRole('button', { name: 'Mute microphone', exact: true }).press('Space')
  await expect(panel.getByRole('status')).toHaveText('Mic muted')
  await expect.poll(finishedSounds).toEqual([true])

  await panel.getByRole('button', { name: 'Unmute microphone' }).click()
  await expect(panel.getByRole('status')).toHaveText('Listening')
  await expect.poll(finishedSounds).toEqual([true, true])

  await panel.getByRole('button', { name: 'End voice conversation' }).click()
  await expect(panel).toBeHidden()
  await expect.poll(finishedSounds).toEqual([true, true, true])
})

for (const width of [1280, 320]) {
  test(`voice controls are usable at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 800 })
    await page.goto('/src/e2e-fixtures/index.html')
    await page.evaluate(() => import('/src/e2e-fixtures/voice-controls.tsx'))
    const wake = page.getByRole('button', { name: 'Enable wake word' })
    await wake.click()
    await expect(page.getByRole('button', { name: 'Disable wake word' })).toHaveAttribute('aria-pressed', 'true')
    await page.getByRole('button', { name: 'Start voice conversation' }).click()
    const panel = page.getByRole('group', { name: 'Voice conversation controls' })
    const status = panel.getByRole('status')
    await expect(status).toContainText('Listening')
    await expect(status).toHaveCSS('position', 'absolute')
    await expect(status).toHaveCSS('width', '1px')
    await expect(panel).toHaveCSS('opacity', '1')
    const box = (await panel.boundingBox())!
    expect(box.x + box.width / 2).toBeCloseTo(width / 2, 0)
    if (width < 768) {
      expect(box.y + box.height).toBeGreaterThan(760)
    }
    const wireframe = panel.locator('canvas')
    await expect(wireframe).toHaveAttribute('data-voice-orb-state', 'listening')
    await expect(wireframe).toHaveCSS('background-image', 'none')
    await expect(wireframe).toHaveCSS('background-color', 'rgba(0, 0, 0, 0)')
    const orbBox = (await wireframe.boundingBox())!
    const micBox = (await panel.getByRole('button', { name: 'Mute microphone' }).boundingBox())!
    const hangUpBox = (await panel.getByRole('button', { name: 'End voice conversation' }).boundingBox())!
    expect(orbBox.x + orbBox.width / 2).toBeCloseTo(width / 2, 0)
    expect(micBox.x + micBox.width).toBeLessThan(orbBox.x)
    expect(hangUpBox.x).toBeGreaterThan(orbBox.x + orbBox.width)
    await expect.poll(() => wireframeWidth(wireframe)).toBeGreaterThan(70)
    const quietWidth = await wireframeWidth(wireframe)
    await expect(panel.getByRole('button', { name: 'Open call chat' })).toBeVisible()
    await panel.getByRole('button', { name: 'Mute microphone' }).click()
    await expect(status).toContainText('Mic muted')
    await expect(wireframe).toHaveAttribute('data-voice-orb-state', 'idle')
    await expect.poll(() => wireframeWidth(wireframe)).toBeLessThan(quietWidth + 6)
    await panel.getByRole('button', { name: 'Unmute microphone' }).click()
    await page.getByRole('button', { name: 'Simulate thinking' }).click()
    await expect(status).toContainText('Thinking')
    await expect(wireframe).toHaveAttribute('data-voice-orb-state', 'thinking')
    await expect.poll(() => wireframeWidth(wireframe)).toBeLessThan(quietWidth + 9)
    await page.getByRole('button', { name: 'Simulate speaking' }).click()
    await expect(status).toHaveText('Jait speaking')
    await expect(wireframe).toHaveAttribute('data-voice-orb-state', 'speaking')
    await expect.poll(() => wireframeWidth(wireframe)).toBeGreaterThan(quietWidth + 10)
    await page.getByRole('button', { name: 'Simulate connecting' }).click()
    await expect(status).toHaveText('Connecting…')
    await expect(wireframe).toHaveAttribute('data-voice-orb-state', 'connecting')
    await panel.getByRole('button', { name: 'End voice conversation' }).click()
    await expect(panel).toBeHidden()
    await expect(page.getByRole('button', { name: 'Start voice conversation' })).toBeVisible()
  })
}

test.describe('mobile live call', () => {
  test.use({ hasTouch: true, viewport: { width: 390, height: 844 } })

  test('minimizes, moves, restores and ends the same call', async ({ page }) => {
    await page.goto('/src/e2e-fixtures/index.html')
    await page.evaluate(() => import('/src/e2e-fixtures/voice-controls.tsx'))
    await page.getByRole('button', { name: 'Start voice conversation' }).tap()
    const panel = page.getByRole('group', { name: 'Voice conversation controls' })
    await expect(panel).toHaveCSS('opacity', '1')
    await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/voice-call-mobile.png') })
    await panel.getByRole('button', { name: 'Mute microphone' }).tap()
    await panel.getByRole('button', { name: 'Minimize voice conversation controls' }).tap()
    const globe = page.getByRole('button', { name: 'Open call chat and restore voice controls' })
    await expect(globe).toBeFocused()
    await expect(globe.getByRole('status')).toHaveText('Mic muted')
    const start = (await globe.boundingBox())!
    const cdp = await page.context().newCDPSession(page)
    const from = { x: start.x + start.width / 2, y: start.y + start.height / 2 }
    await cdp.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [from] })
    await cdp.send('Input.dispatchTouchEvent', { type: 'touchMove', touchPoints: [{ x: 70, y: 430 }] })
    await cdp.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] })
    await cdp.detach()
    const end = (await globe.boundingBox())!
    expect(end.x).toBeLessThan(start.x - 100)
    expect(end.y).toBeLessThan(start.y - 100)
    await expect(panel).toBeHidden()
    await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/voice-globe-mobile.png') })
    await globe.tap()
    await expect(panel.getByRole('button', { name: 'Minimize voice conversation controls' })).toBeFocused()
    await expect(panel.getByRole('button', { name: 'Unmute microphone' })).toBeVisible()
    await panel.getByRole('button', { name: 'End voice conversation' }).tap()
    await expect(page.getByRole('button', { name: 'Start voice conversation' })).toBeVisible()
  })
})

test('Tauri keeps the top-center call panel open when using the sidebar and workspace', async ({ page }) => {
  const width = 1100
  await page.setViewportSize({ width, height: 640 })
  await page.addInitScript(() => {
    Object.assign(window, { jaitDesktop: { getInfo: async () => ({ platform: 'linux' }) } })
  })
  await page.goto('/src/e2e-fixtures/index.html')
  await page.evaluate(() => import('/src/e2e-fixtures/voice-controls.tsx'))

  const sidebar = page.getByRole('complementary', { name: 'Workspace sidebar' })
  const start = sidebar.getByRole('button', { name: 'Start voice call' })
  const navigation = sidebar.getByRole('navigation', { name: 'Main navigation' })
  await expect(start).toBeVisible()
  const startBox = (await start.boundingBox())!
  const navigationBox = (await navigation.boundingBox())!
  expect(startBox.y).toBeGreaterThanOrEqual(navigationBox.y + navigationBox.height)
  await start.click()

  const panel = page.locator('#voice-call-panel')
  const status = panel.getByRole('status')
  await expect(status).toContainText('Listening')
  await expect(panel).toHaveCSS('opacity', '1')
  const box = (await panel.boundingBox())!
  expect(box.x + box.width / 2).toBeCloseTo(width / 2, 0)
  expect(box.y).toBeLessThan(48)
  await page.getByRole('button', { name: 'Simulate speaking' }).click()
  await expect(status).toHaveText('Jait speaking')
  await expect.poll(() => wireframeWidth(panel.locator('canvas'))).toBeGreaterThan(110)
  await panel.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/voice-wireframe-tauri.png') })
  await panel.getByRole('button', { name: 'Mute microphone' }).click()
  await expect(status).toHaveText('Jait speaking')
  await page.getByRole('button', { name: 'Simulate listening' }).click()
  await expect(status).toHaveText('Mic muted')
  await panel.getByRole('button', { name: 'Unmute microphone' }).click()

  await page.getByRole('button', { name: 'Simulate connection error' }).click()
  await expect(status.getByText('Connection error')).toBeVisible()
  await expect(panel.locator('canvas')).toHaveAttribute('data-voice-orb-state', 'error')
  await sidebar.getByRole('button', { name: 'Collapse sidebar' }).click()
  await sidebar.getByRole('button', { name: 'Voice conversation' }).click()
  await expect(panel).toBeFocused()
  await panel.getByRole('button', { name: 'Retry voice connection' }).click()
  await expect(status).toContainText('Listening')

  const exitPositions = await panel.getByRole('button', { name: 'End voice conversation' }).evaluate(button => {
    const panel = button.closest('[role="group"]')!
    const startY = panel.getBoundingClientRect().y
    button.click()
    return new Promise<{ startY: number; finalY: number }>(resolve => {
      let finalY = startY
      function measure() {
        if (!panel.isConnected) {
          resolve({ startY, finalY })
          return
        }
        finalY = panel.getBoundingClientRect().y
        requestAnimationFrame(measure)
      }
      requestAnimationFrame(measure)
    })
  })
  expect(exitPositions.finalY).toBeLessThan(exitPositions.startY - 15)
  await expect(start).toBeVisible()
  await start.click()
  await expect(status).toContainText('Listening')
})

test('compact call window shows tool, approval, and reconnecting activity', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 })
  await page.goto('/src/e2e-fixtures/index.html')
  await page.evaluate(() => import('/src/e2e-fixtures/voice-controls.tsx'))
  await page.getByRole('button', { name: 'Start voice conversation' }).click()
  const panel = page.getByRole('group', { name: 'Voice conversation controls' })
  const status = panel.getByRole('status')

  await page.getByRole('button', { name: 'Simulate tool running' }).click()
  await expect(status).toContainText('Running Screen share')
  await expect(panel.locator('canvas')).toHaveAttribute('data-voice-orb-state', 'tool')
  await expect(panel.locator('[data-voice-activity]')).toHaveText('Running Screen share…')
  await expect(panel.getByRole('button', { name: 'Mute microphone' })).toBeVisible()
  await expect(panel.getByRole('button', { name: 'End voice conversation' })).toBeVisible()

  await page.getByRole('button', { name: 'Simulate approval needed' }).click()
  await expect(status).toContainText('Approval needed for Computer act')
  await expect(panel.locator('canvas')).toHaveAttribute('data-voice-orb-state', 'approval')
  await expect(panel.getByRole('button', { name: 'Review approval in call chat' })).toBeVisible()
  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/voice-call-approval.png') })

  await page.getByRole('button', { name: 'Simulate device approval' }).click()
  await expect(status).toContainText('Approve Screen share on the target device')
  await expect(panel.getByRole('button', { name: 'Open call chat', exact: true })).toBeVisible()

  await page.getByRole('button', { name: 'Simulate reconnecting' }).click()
  await expect(status).toContainText('Reconnecting to the call')
  await expect(panel.locator('canvas')).toHaveAttribute('data-voice-orb-state', 'reconnecting')
  await expect(panel.locator('[data-voice-activity]')).toHaveText('Reconnecting to the call…')
})
