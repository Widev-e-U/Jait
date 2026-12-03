import { expect, test } from '@playwright/test'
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

test('chat send stops the microphone and sends one cleaned message', async ({ page }) => {
  await page.setViewportSize({ width: 864, height: 360 })
  await page.goto('/src/e2e-fixtures/index.html?dictation')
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
  await expect(page.getByRole('button', { name: 'Transcribing dictation' })).toBeDisabled()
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
  await expect(page.getByRole('alert')).toHaveText('No speech detected.')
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
