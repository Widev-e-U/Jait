import { expect, test, type Page } from '@playwright/test'
import { mkdir } from 'node:fs/promises'
import { resolve } from 'node:path'

for (const variant of ['assistant', 'messenger']) {
  test(`recording meter has visible bars on mobile in ${variant}`, async ({ page }) => {
    await page.setViewportSize({ width: 320, height: 640 })
    await page.goto(`/src/e2e-fixtures/index.html${variant === 'messenger' ? '?messenger' : ''}`)
    await page.evaluate(() => import('/src/e2e-fixtures/voice-meter.tsx'))
    const stop = page.getByRole('button', { name: 'Finish dictation' })
    await expect(stop).toBeVisible()
    const meter = stop.locator('..').locator('span').filter({ has: page.locator('span[style*="height"]') }).last()
    await expect(meter).toBeVisible()
    const bars = meter.locator('span[style*="height"]')
    expect(await bars.count()).toBeGreaterThan(1)
    const first = await bars.first().boundingBox()
    expect(first!.width).toBeGreaterThanOrEqual(2)
    await expect(bars.first()).toHaveCSS('height', '1px')
    await expect.poll(async () => Number.parseFloat(await bars.last().evaluate(node => (node as HTMLElement).style.height))).toBeGreaterThan(2)
    await expect(bars.first()).toHaveCSS('height', '1px')
    await expect(stop.locator('..').locator('.animate-pulse')).toHaveCount(0)
    const box = (await meter.boundingBox())!
    expect(box.width).toBeGreaterThan(80)
    expect(box.x + box.width).toBeLessThanOrEqual(320)
  })
}

async function openDictationComposer(page: Page, running = false) {
  await page.goto(`/src/e2e-fixtures/index.html?dictation${running ? '&running' : ''}`)
  await page.evaluate(() => import('/src/e2e-fixtures/voice-meter.tsx'))
  await page.evaluate(() => {
    const audio = new AudioContext()
    Object.defineProperty(navigator.mediaDevices, 'getUserMedia', {
      configurable: true,
      value: async () => {
        const tone = audio.createOscillator()
        const destination = audio.createMediaStreamDestination()
        tone.connect(destination)
        tone.start()
        await audio.resume()
        return destination.stream
      },
    })
  })
}

test('chat send stops the microphone and sends one cleaned message', async ({ page }) => {
  await page.setViewportSize({ width: 864, height: 360 })
  await openDictationComposer(page)
  let completeTranscription: (text: string) => Promise<void> = async () => {}
  let requests = 0
  await page.route('**/api/voice/transcribe-audio', async (route) => {
    const body = route.request().postDataJSON()
    expect(body).toMatchObject({ chatDictation: true, sessionId: 'fixture-chat' })
    expect(body.audioBase64.length).toBeGreaterThan(64)
    completeTranscription = async (text) => { await route.fulfill({ json: { text } }) }
    requests++
  })
  const start = page.getByRole('button', { name: 'Voice input', exact: true })
  const send = page.getByRole('button', { name: 'Stop recording and send', exact: true })
  const messages = page.getByRole('region', { name: 'Sent messages' })
  const editor = page.locator('[contenteditable="true"]')
  await start.click()
  await expect(send).toBeEnabled()
  await expect(page.getByRole('button', { name: 'Finish dictation' })).toBeVisible()
  // Wait for the synthetic microphone to produce samples before stopping WebM.
  await page.waitForTimeout(300)
  if (process.env.JAIT_DICTATION_SCREENSHOT === '1') {
    const shots = resolve(__dirname, '../../.jait/shots')
    await mkdir(shots, { recursive: true })
    await page.screenshot({ path: resolve(shots, 'chat-dictation-send.png') })
  }
  await send.click()
  await expect.poll(() => requests).toBe(1)
  await expect(page.getByRole('button', { name: 'Finish dictation' })).toHaveCount(0)
  await expect(page.getByRole('button', { name: 'Stop transcription', exact: true })).toBeEnabled()
  await expect(messages).toBeEmpty()
  await completeTranscription('Ähm, prüf [Stöhnen] bitte den Termin um drei.')
  await expect(messages.locator('p')).toHaveText(['prüf bitte den Termin um drei.'])
  await expect(start).toBeVisible()

  await editor.fill('Bestehender Entwurf')
  await start.click()
  await page.waitForTimeout(300)
  await send.click()
  await expect.poll(() => requests).toBe(2)
  await completeTranscription('Äh. [Seufzen]')
  await expect(page.getByRole('alert')).toHaveText('No speech detected. Check that the right microphone is selected in your browser or device settings, then try again.')
  await expect(editor).toHaveText('Bestehender Entwurf')
  await expect(messages.locator('p')).toHaveCount(1)

  await start.click()
  await page.waitForTimeout(300)
  await page.getByRole('button', { name: 'Finish dictation' }).click()
  await expect.poll(() => requests).toBe(3)
  await completeTranscription('Äh, mit Ergänzung.')
  await expect(editor).toHaveText('Bestehender Entwurf mit Ergänzung.')
  await expect(messages.locator('p')).toHaveCount(1)
})

function visibleIconEdges(icon: SVGSVGElement) {
  const bounds = icon.getBBox()
  const toScreen = icon.getScreenCTM()!
  const halfStroke = Number.parseFloat(getComputedStyle(icon).strokeWidth) / 2
  return {
    left: toScreen.e + (bounds.x - halfStroke) * toScreen.a,
    right: toScreen.e + (bounds.x + bounds.width + halfStroke) * toScreen.a,
  }
}

test('chat balances the visible composer gaps before and during dictation and shows one mobile transcription stop button', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 640 })
  await openDictationComposer(page)
  const composer = page.getByTestId('chat-composer')
  const mic = composer.getByRole('button', { name: 'Voice input' })
  const attach = composer.getByRole('button', { name: 'Attach files' })
  const send = composer.getByRole('button', { name: 'Send message' })
  const finish = composer.getByRole('button', { name: 'Finish dictation' })
  const dictationSend = composer.getByRole('button', { name: 'Stop recording and send' })
  const widths = [864, 320, 390]
  const idleGaps = new Map<number, number>()

  for (const width of widths) {
    await page.setViewportSize({ width, height: 640 })
    const [attachmentIcon, micIcon, sendBox] = await Promise.all([
      attach.locator('svg').evaluate(visibleIconEdges),
      mic.locator('svg').evaluate(visibleIconEdges),
      send.boundingBox(),
    ])
    const attachmentToMic = micIcon.left - attachmentIcon.right
    const micToSend = sendBox!.x - micIcon.right
    expect(attachmentToMic).toBeGreaterThan(0)
    expect(micToSend).toBeGreaterThan(0)
    expect(Math.abs(attachmentToMic - micToSend)).toBeLessThanOrEqual(1)
    expect(sendBox!.x + sendBox!.width).toBeLessThan(width)
    idleGaps.set(width, attachmentToMic)
  }

  const shots = process.env.JAIT_DICTATION_SCREENSHOT === '1' ? resolve(__dirname, '../../.jait/shots') : undefined
  if (shots) {
    await mkdir(shots, { recursive: true })
    await page.evaluate(() => document.documentElement.classList.add('dark'))
    await composer.screenshot({ path: resolve(shots, 'chat-mobile-composer-spacing.png') })
  }

  let finishTranscription!: () => void
  const pendingTranscription = new Promise<void>(resolve => { finishTranscription = resolve })
  await page.route('**/api/voice/transcribe-audio', async route => {
    await pendingTranscription
    await route.fulfill({ json: { text: 'Bitte prüf den Termin.' } })
  })
  await mic.click()
  await expect(dictationSend).toBeEnabled()
  for (const width of widths) {
    await page.setViewportSize({ width, height: 640 })
    const [finishIcon, sendBox] = await Promise.all([
      finish.locator('svg').evaluate(visibleIconEdges),
      dictationSend.boundingBox(),
    ])
    const finishToSend = sendBox!.x - finishIcon.right
    const attachmentToMic = idleGaps.get(width)!
    expect(
      Math.abs(finishToSend - attachmentToMic),
      `At ${width}px, dictation gap ${finishToSend}px should match idle gap ${attachmentToMic}px`,
    ).toBeLessThanOrEqual(1)
    expect(sendBox!.x + sendBox!.width).toBeLessThan(width)
  }

  // Wait for the synthetic microphone to produce samples before stopping WebM.
  await page.waitForTimeout(300)
  if (shots) {
    await page.mouse.move(0, 0)
    await composer.screenshot({ path: resolve(shots, 'chat-mobile-composer-dictating.png') })
  }
  await dictationSend.click()
  try {
    const transcribing = composer.getByRole('button', { name: 'Stop transcription', exact: true })
    const spinners = composer.locator('svg[class*="animate-spin"]')
    await expect(transcribing).toBeEnabled()
    await expect(transcribing.locator('.lucide-square')).toBeVisible()
    await expect(transcribing.locator('svg[class*="animate-spin"]')).toBeVisible()
    await expect(spinners).toHaveCount(1)
    await expect(composer.getByRole('status')).toHaveText('Transcribing...')
    await expect(composer.getByRole('status')).toHaveClass('sr-only')
    if (shots) await composer.screenshot({ path: resolve(shots, 'chat-mobile-transcribing.png') })
  } finally {
    finishTranscription()
  }
  await expect(page.getByRole('region', { name: 'Sent messages' })).toHaveText('Bitte prüf den Termin.')
  await expect(mic).toBeVisible()
})

test('mobile transcription can be stopped while a reply keeps running', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 640 })
  await openDictationComposer(page, true)
  const composer = page.getByTestId('chat-composer')
  const mic = composer.getByRole('button', { name: 'Voice input', exact: true })
  const stopGenerating = composer.getByRole('button', { name: 'Stop generating', exact: true })
  const stopTranscription = composer.getByRole('button', { name: 'Stop transcription', exact: true })
  const editor = composer.getByRole('textbox')
  const messages = page.getByRole('region', { name: 'Sent messages' })
  const spinners = composer.locator('svg[class*="animate-spin"]')
  let requests = 0
  let releaseFirstRequest!: () => void
  const firstRequest = new Promise<void>((resolve) => { releaseFirstRequest = resolve })
  await page.route('**/api/voice/transcribe-audio', async (route) => {
    if (++requests === 1) {
      await firstRequest
      return route.abort()
    }
    await route.fulfill({ json: { text: 'Neue Aufnahme.' } })
  })

  await expect(stopGenerating).toBeEnabled()
  const attachmentIcon = await composer.getByRole('button', { name: 'Attach files' }).locator('svg').evaluate(visibleIconEdges)
  const micIcon = await mic.locator('svg').evaluate(visibleIconEdges)
  const stopBox = (await stopGenerating.boundingBox())!
  expect(Math.abs((micIcon.left - attachmentIcon.right) - (stopBox.x - micIcon.right))).toBeLessThanOrEqual(1)
  await expect(spinners).toHaveCount(1)
  const shots = process.env.JAIT_DICTATION_SCREENSHOT === '1' ? resolve(__dirname, '../../.jait/shots') : undefined
  if (shots) {
    await mkdir(shots, { recursive: true })
    await page.evaluate(() => document.documentElement.classList.add('dark'))
    await composer.screenshot({ path: resolve(shots, 'chat-mobile-stop-generating.png') })
  }
  await editor.fill('Bestehender Entwurf')
  await mic.click()
  // Wait for the synthetic microphone to produce samples before stopping WebM.
  await page.waitForTimeout(300)
  await composer.getByRole('button', { name: 'Stop recording and send', exact: true }).click()
  await expect.poll(() => requests).toBe(1)
  await expect(stopTranscription).toBeEnabled()
  await expect(stopGenerating).toHaveCount(0)
  await expect(spinners).toHaveCount(1)
  if (shots) await composer.screenshot({ path: resolve(shots, 'chat-mobile-stop-transcription.png') })

  const aborted = page.waitForEvent('requestfailed', { predicate: (request) => request.url().endsWith('/api/voice/transcribe-audio') })
  try {
    await stopTranscription.click()
    expect((await aborted).failure()?.errorText).toBe('net::ERR_ABORTED')
    await expect(stopGenerating).toBeEnabled()
    await expect(editor).toHaveText('Bestehender Entwurf')
    await expect(messages).toBeEmpty()
    await expect(page.getByRole('alert')).toHaveCount(0)

    await mic.click()
    await page.waitForTimeout(300)
    await composer.getByRole('button', { name: 'Finish dictation', exact: true }).click()
    await expect(editor).toHaveText('Bestehender Entwurf Neue Aufnahme.')
    await expect(stopGenerating).toBeEnabled()
    await expect(messages).toBeEmpty()
  } finally {
    releaseFirstRequest()
  }
})
