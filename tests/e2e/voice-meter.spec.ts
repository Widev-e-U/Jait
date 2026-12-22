import { installSyntheticMicrophone } from './helpers/synthetic-microphone'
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
  await installSyntheticMicrophone(page)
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

test('dictation follows the caret past an image and select all highlights inline items', async ({ page }) => {
  await page.setViewportSize({ width: 864, height: 360 })
  await page.goto('/src/e2e-fixtures/index.html?dictation&reference')
  await page.evaluate(() => import('/src/e2e-fixtures/voice-meter.tsx'))
  await installSyntheticMicrophone(page)
  await page.route('**/api/voice/transcribe-audio', route => route.fulfill({ json: { text: 'Review the diagram.' } }))

  const editor = page.locator('[contenteditable="true"]')
  const reference = editor.locator('[data-segment-type="file"]')
  await expect(reference).toHaveText('meeting.md')
  await editor.press('End')
  await editor.evaluate(async element => {
    const canvas = document.createElement('canvas')
    canvas.width = canvas.height = 96
    const context = canvas.getContext('2d')!
    context.fillStyle = '#c9e6f0'
    context.fillRect(0, 0, 96, 96)
    context.fillStyle = '#347389'
    context.fillRect(19, 51, 14, 25)
    context.fillRect(41, 38, 14, 38)
    context.fillRect(63, 23, 14, 53)
    const blob = await new Promise<Blob>(resolve => canvas.toBlob(result => resolve(result!)))
    const clipboardData = new DataTransfer()
    clipboardData.items.add(new File([blob], 'diagram.png', { type: 'image/png' }))
    element.dispatchEvent(new ClipboardEvent('paste', { clipboardData, bubbles: true, cancelable: true }))
  })
  const image = editor.locator('[data-segment-type="image"]')
  await expect(image.getByAltText('diagram.png')).toBeVisible()
  await editor.press('ControlOrMeta+End')
  await page.keyboard.insertText('Then check the notes.')
  await expect(editor).toContainText('Then check the notes.')
  await editor.evaluate(element => {
    const imageChip = element.querySelector('[data-segment-type="image"]')!
    const range = document.createRange()
    range.setStartAfter(imageChip)
    range.collapse(true)
    window.getSelection()!.removeAllRanges()
    window.getSelection()!.addRange(range)
  })

  await page.getByRole('button', { name: 'Voice input', exact: true }).click()
  const finish = page.getByRole('button', { name: 'Finish dictation' })
  await expect(finish).toBeVisible()
  // Allow the synthetic microphone to produce samples before stopping WebM.
  await page.waitForTimeout(300)
  await finish.click()
  await expect.poll(() => image.evaluate(node => node.nextSibling?.textContent?.trim())).toBe('Review the diagram.')
  await expect(editor).toContainText('Review the diagram. Then check the notes.')

  const unselectedShadow = await image.evaluate(node => getComputedStyle(node).boxShadow)
  await editor.press('ControlOrMeta+a')
  await expect(editor.locator('[data-composer-selected]')).toHaveCount(2)
  for (const chip of [image, reference]) {
    await expect.poll(() => chip.evaluate(node => getComputedStyle(node).boxShadow)).not.toBe(unselectedShadow)
  }
  if (process.env.JAIT_DICTATION_SCREENSHOT === '1') {
    const shots = resolve(__dirname, '../../.jait/shots')
    await mkdir(shots, { recursive: true })
    await page.screenshot({ path: resolve(shots, 'chat-composer-inline-selection.png') })
  }
  await editor.press('ArrowRight')
  await expect(editor.locator('[data-composer-selected]')).toHaveCount(0)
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

async function openSentMessageDictation(page: Page) {
  await page.setViewportSize({ width: 1100, height: 550 })
  await page.goto('/src/e2e-fixtures/queue-edit-workspace.html?sent-dictation')
  await installSyntheticMicrophone(page)
  const bubbles = page.locator('[data-message-from="user"][class~="rounded-lg"]')
  const bubble = bubbles.filter({ hasText: 'Ergänze bitte die nächsten Schritte.' })
  const referenceBubble = bubbles.filter({ hasText: 'Kannst du die Änderungen kurz zusammenfassen?' })
  const cancelEdit = page.getByRole('button', { name: 'Cancel editing message' })
  const edit = page.getByTestId('chat-composer').filter({ has: cancelEdit })
  const dock = page.locator('[data-chat-composer-dock]')
  return { bubble, referenceBubble, cancelEdit, edit, dock }
}

test('dictation follows the microphone used and the editor keeps the message color', async ({ page }) => {
  const { bubble, referenceBubble, edit, dock } = await openSentMessageDictation(page)
  const draftFrame = dock.locator('.ui-inset-surface')
  const editText = edit.getByRole('textbox')
  const draftText = dock.getByRole('textbox')
  const editMic = edit.getByRole('button', { name: 'Voice input', exact: true })
  const draftMic = dock.getByRole('button', { name: 'Voice input', exact: true })
  const editFinish = edit.getByRole('button', { name: 'Finish dictation', exact: true })
  const draftFinish = dock.getByRole('button', { name: 'Finish dictation', exact: true })
  let requests = 0
  await page.route('**/api/voice/transcribe-audio', async (route) => {
    expect(route.request().postDataJSON()).toMatchObject({ chatDictation: true, sessionId: 'queue-edit-fixture' })
    const text = ['Und nenne die Zuständigkeiten.', 'Markiere offene Fragen.'][requests++]
    await route.fulfill({ json: { text } })
  })

  await page.evaluate(() => document.documentElement.classList.add('dark'))
  const bubbleColor = await bubble.evaluate(el => getComputedStyle(el).backgroundColor)
  const draftColor = await draftFrame.evaluate(el => getComputedStyle(el).backgroundColor)
  await bubble.click()
  await expect(edit).toHaveCSS('background-color', bubbleColor)
  await expect(draftFrame).toHaveCSS('background-color', draftColor)
  expect(bubbleColor).not.toBe(draftColor)
  await page.evaluate(() => document.documentElement.classList.remove('dark'))
  await expect.poll(async () => {
    const [editorColor, referenceColor] = await Promise.all([
      edit.evaluate(el => getComputedStyle(el).backgroundColor),
      referenceBubble.evaluate(el => getComputedStyle(el).backgroundColor),
    ])
    return editorColor === referenceColor
  }).toBe(true)
  await page.evaluate(() => document.documentElement.classList.add('dark'))

  await expect(editText).toHaveText('Ergänze bitte die nächsten Schritte.')
  await editMic.click()
  await expect(editFinish).toBeVisible()
  await expect(draftFinish).toHaveCount(0)
  await expect(draftMic).toBeDisabled()
  // Give the synthetic microphone time to produce an audio chunk.
  await page.waitForTimeout(300)
  await editFinish.click()
  await expect(editText).toHaveText('Ergänze bitte die nächsten Schritte. Und nenne die Zuständigkeiten.')
  await expect(draftText).toHaveText('Vergleiche danach die beiden Entwürfe.')
  if (process.env.JAIT_EDIT_DICTATION_SCREENSHOT === '1') {
    const shots = resolve(__dirname, '../../.jait/shots')
    await mkdir(shots, { recursive: true })
    await page.mouse.move(8, 8)
    await page.screenshot({ path: resolve(shots, 'edit-user-message-dictation.png') })
  }

  await draftMic.click()
  await expect(draftFinish).toBeVisible()
  await expect(editFinish).toHaveCount(0)
  await expect(editMic).toBeDisabled()
  await page.waitForTimeout(300)
  await draftFinish.click()
  await expect(draftText).toHaveText('Vergleiche danach die beiden Entwürfe. Markiere offene Fragen.')
  await expect(editText).toHaveText('Ergänze bitte die nächsten Schritte. Und nenne die Zuständigkeiten.')
  await edit.getByRole('button', { name: 'Send message', exact: true }).click()
  await expect(bubble.getByText('Ergänze bitte die nächsten Schritte. Und nenne die Zuständigkeiten.', { exact: true })).toBeVisible()
  expect(requests).toBe(2)
})

test('closing the message editor discards its recording and any pending transcript', async ({ page }) => {
  const { bubble, cancelEdit, edit, dock } = await openSentMessageDictation(page)
  const editMic = edit.getByRole('button', { name: 'Voice input', exact: true })
  const draftMic = dock.getByRole('button', { name: 'Voice input', exact: true })
  const finish = edit.getByRole('button', { name: 'Finish dictation', exact: true })
  let releaseTranscription!: () => void
  const transcription = new Promise<void>(resolve => { releaseTranscription = resolve })
  await page.route('**/api/voice/transcribe-audio', async (route) => {
    await transcription
    await route.abort()
  })

  try {
    await bubble.click()
    await editMic.click()
    await expect(finish).toBeVisible()
    await cancelEdit.click()
    await expect(draftMic).toBeEnabled()
    await expect(bubble.getByText('Ergänze bitte die nächsten Schritte.', { exact: true })).toBeVisible()

    await bubble.click()
    await editMic.click()
    await expect(finish).toBeVisible()
    await page.waitForTimeout(300)
    const request = page.waitForRequest(req => req.method() === 'POST' && req.url().endsWith('/api/voice/transcribe-audio'))
    await finish.click()
    const pending = await request
    await expect(edit.getByRole('button', { name: 'Stop transcription', exact: true })).toBeVisible()
    await expect(dock.getByRole('button', { name: 'Stop transcription', exact: true })).toHaveCount(0)
    const aborted = page.waitForEvent('requestfailed', { predicate: req => req === pending })
    await cancelEdit.click()
    expect((await aborted).failure()?.errorText).toBe('net::ERR_ABORTED')
    await expect(draftMic).toBeEnabled()
    await expect(dock.getByRole('textbox')).toHaveText('Vergleiche danach die beiden Entwürfe.')
  } finally {
    releaseTranscription()
  }
})
