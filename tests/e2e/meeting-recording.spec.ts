import { expect, test, type Page } from '@playwright/test'
import path from 'node:path'

const setup = { configured: true, hasObsidianToken: false, parakeetUrl: 'http://127.0.0.1:18170', chatProvider: 'Codex' }
const screenshotPngBase64 = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII='

test('mini meeting chat uses the standard composer at desktop window widths', async ({ page }) => {
  await page.setViewportSize({ width: 380, height: 480 })
  const actions: Array<{ name: string; attachment?: { name: string } }> = []
  await page.exposeFunction('meetingChatAction', (action: typeof actions[number]) => actions.push(action))
  await page.addInitScript(() => {
    Object.assign(window, { __JAIT_MEETING_CHAT__: true })
    window.jaitMeetingWindow = { startDrag: async () => {}, send: async (message: any) => {
      if (message.type === 'chatReady') document.body.dataset.ready = 'true'
      if (message.type === 'action') await (window as any).meetingChatAction(message.action)
    } }
  })
  await page.goto('/src/e2e-fixtures/index.html')
  await page.evaluate(() => import('/src/e2e-fixtures/meeting-recording.tsx'))
  await expect(page.locator('body')).toHaveAttribute('data-ready', 'true')
  await page.evaluate(() => window.dispatchEvent(new CustomEvent('jait:meeting-window', { detail: {
    type: 'chatState', dark: true, state: {
      phase: 'recording', chatOpen: true, review: '', model: 'Codex', attachments: [],
      transcript: { lines: [{ speaker: 'Maya', text: 'I’ll update the release notes after the design review.' },
        { speaker: 'Jakob', text: 'Let’s ship the dashboard on Thursday.' }] },
      chatMessages: [
        { role: 'user', content: 'When are we shipping?' },
        { role: 'assistant', content: 'Jakob proposed **Thursday** for the dashboard release.' },
        { role: 'user', content: 'Who’s writing the release notes?' },
        { role: 'assistant', content: 'Maya will update the notes after the design review.' },
      ],
    },
  } })))
  const composer = page.getByTestId('chat-composer')
  const editor = composer.getByRole('textbox', { name: 'Message' })
  const send = composer.getByRole('button', { name: 'Send message' })
  await expect(send).toBeDisabled()
  await editor.fill('What do we still need to confirm before Thursday?')
  await expect(send).toBeEnabled()
  expect((await send.boundingBox())!.y).toBeGreaterThan((await editor.boundingBox())!.y + (await editor.boundingBox())!.height)
  await composer.getByRole('button', { name: 'Suggested questions' }).click()
  await page.getByRole('menuitem', { name: 'Who agreed to do what?' }).click()
  await expect(editor).toContainText('Who agreed to do what?')
  await expect(editor).toBeFocused()
  await page.setViewportSize({ width: 350, height: 300 })
  await expect(composer.getByRole('button', { name: 'Meeting privacy' })).toBeInViewport({ ratio: 1 })
  await expect(send).toBeInViewport({ ratio: 1 })
  const history = page.getByRole('log', { name: 'Meeting chat messages' })
  await expect.poll(() => history.evaluate(el => el.scrollHeight - el.clientHeight - el.scrollTop)).toBeLessThan(2)
  await history.hover()
  await page.mouse.wheel(0, -400)
  await page.getByRole('button', { name: 'Scroll to latest message' }).click()
  await expect.poll(() => history.evaluate(el => el.scrollHeight - el.clientHeight - el.scrollTop)).toBeLessThan(2)
  await composer.getByRole('button', { name: 'Meeting provider' }).click()
  await expect(page.getByText('Codex')).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(page.getByText('Codex')).toHaveCount(0)
  await editor.evaluate((element, base64) => {
    const transfer = new DataTransfer()
    const bytes = Uint8Array.from(atob(base64), character => character.charCodeAt(0))
    transfer.items.add(new File([bytes], 'slide.png', { type: 'image/png' }))
    element.dispatchEvent(new DragEvent('drop', { bubbles: true, dataTransfer: transfer, cancelable: true }))
    element.dispatchEvent(new ClipboardEvent('paste', { bubbles: true, clipboardData: transfer, cancelable: true }))
  }, screenshotPngBase64)
  await expect.poll(() => actions.map(action => action.attachment?.name)).toEqual(['slide.png', 'slide.png'])
  await expect(editor).toContainText('What do we still need')
  const picker = page.waitForEvent('filechooser')
  await composer.getByRole('button', { name: 'Add screenshots to the meeting note' }).click()
  await (await picker).setFiles({ name: 'picker.png', mimeType: 'image/png', buffer: Buffer.from(screenshotPngBase64, 'base64') })
  await expect.poll(() => actions.at(-1)?.attachment?.name).toBe('picker.png')
  await editor.fill('a'.repeat(2001))
  await expect(send).toBeDisabled()
  await editor.press('Enter')
  await expect(editor).toHaveText('a'.repeat(2001))
  await page.mouse.move(1, 1)
  await page.setViewportSize({ width: 358, height: 480 })
  await editor.fill('What do we still need to confirm before Thursday?')
  await expect(send).toBeEnabled()
  await expect(page.getByRole('tooltip')).toHaveCount(0)
  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/meeting-chat-mini.png'), animations: 'disabled' })
  await editor.fill('Is the design ready?')
  await send.click()
  await expect.poll(() => actions.at(-1)).toEqual({ name: 'askMeeting', text: 'Is the design ready?' })
  await expect(editor).toBeEmpty()
})

test('floating desktop recorder keeps the main app usable and saves live edits', async ({ page, context, browserName }) => {
  // This scenario includes timed dictation, saving, reopening and editing the note.
  test.setTimeout(60_000)
  await page.setViewportSize({ width: 1120, height: 740 })
  await page.addInitScript(() => localStorage.setItem('jait-auth-token', 'fixture-token'))
  let floating: Page | undefined
  let chatFloating: Page | undefined
  let visible = false
  let chatVisible = false
  await page.exposeFunction('meetingWindowFixture', async (action: 'prepare' | 'show' | 'hide' | 'show_chat' | 'hide_chat' | 'message', message?: unknown) => {
    if (action === 'prepare') {
      if (!floating) {
        floating = await context.newPage()
        await floating.setViewportSize({ width: 620, height: 480 })
        await floating.exposeFunction('sendMeetingWindowFixture', async message => {
          await page.evaluate(detail => window.dispatchEvent(new CustomEvent('jait:meeting-window', { detail })), message)
        })
        await floating.addInitScript(() => {
          Object.assign(window, { dragCalls: 0 })
          window.jaitMeetingWindow = {
            send: (window as any).sendMeetingWindowFixture,
            startDrag: async () => { (window as any).dragCalls++ },
          }
        })
        await floating.goto('/src/e2e-fixtures/index.html')
        await floating.evaluate(() => import('/src/e2e-fixtures/meeting-recording.tsx'))
      }
      return
    }
    if (action === 'show_chat') {
      if (!chatFloating) {
        chatFloating = await context.newPage()
        await chatFloating.setViewportSize({ width: 380, height: 480 })
        await chatFloating.exposeFunction('sendMeetingChatFixture', async message => {
          await page.evaluate(detail => window.dispatchEvent(new CustomEvent('jait:meeting-window', { detail })), message)
        })
        await chatFloating.addInitScript(() => {
          Object.assign(window, { __JAIT_MEETING_CHAT__: true, dragCalls: 0 })
          window.jaitMeetingWindow = {
            send: (window as any).sendMeetingChatFixture,
            startDrag: async () => { (window as any).dragCalls++ },
          }
        })
        await chatFloating.goto('/src/e2e-fixtures/index.html')
        await chatFloating.evaluate(() => import('/src/e2e-fixtures/meeting-recording.tsx'))
      }
      chatVisible = true
      return
    }
    if (action === 'hide_chat') { chatVisible = false; return }
    if (action === 'message') {
      const type = (message as { type?: string } | undefined)?.type ?? ''
      const target = type.startsWith('chat') ? chatFloating : floating
      await target?.evaluate(detail => window.dispatchEvent(new CustomEvent('jait:meeting-window', { detail })), message)
    } else {
      visible = action === 'show'
      if (!visible) chatVisible = false
    }
  })
  const captureReady = Promise.withResolvers<void>()
  await page.exposeFunction('waitForMeetingCaptureFixture', () => captureReady.promise)
  await page.addInitScript(() => {
    const fixture = window as any
    window.jaitDesktop = {
      platform: 'desktop', nativePlatform: 'win32', meetingWindow: fixture.meetingWindowFixture,
    } as Window['jaitDesktop']
    Object.defineProperty(navigator.mediaDevices, 'getUserMedia', { value: async () => {
      await fixture.waitForMeetingCaptureFixture()
      const context = new AudioContext({ sampleRate: 16000 })
      const destination = context.createMediaStreamDestination()
      const oscillator = context.createOscillator()
      oscillator.connect(destination)
      oscillator.start()
      destination.stream.getAudioTracks()[0].addEventListener('ended', () => void context.close())
      return destination.stream
    } })
  })
  let configured = false
  let stage = 'uploading'
  let finishSummary = false
  let uploaded = 0
  let transcript = ''
  let receivedFullClip = false
  const askRequests: Array<{ transcript: string; question: string; history: Array<{ role: string; content: string }> }> = []
  const attachRequests: Array<{ attachments: Array<{ id: string; name: string; mimeType: string; data: string }> }> = []
  const rejectFirstUpload = Promise.withResolvers<void>()
  const entry = { id: 'meeting-fixture', path: 'Meetings/2026/11/2026-11-28 Meeting.md', startedAt: '2026-11-28T09:00:00.000Z' }
  let revision = 1
  let markdown = `# Release planning

## Summary

The team agreed to ship the release on Thursday after the design review.

## Action items

- Maya will update the release notes.
- Jakob will confirm the launch checklist.

## Screenshots

![screen.png](attachments/11111111-2222-4333-8444-555555555555)

## Transcript

    [00:00:00] Maya: I’ll update the release notes.
`
  await page.route('**/api/auth/me', route => route.fulfill({ json: { id: 'meeting-fixture', username: 'Jakob' } }))
  const job = () => ({ id: 'meeting-fixture', stage, uploadedBytes: uploaded, startedAt: '2026-11-28T09:00:00.000Z',
    ...(stage === 'reviewing' ? { transcript } : {}),
    ...(stage === 'complete' ? { notePath: entry.path, noteUrl: `/memory?meeting=${entry.id}` } : {}) })
  await page.route('**/api/meeting-recordings/**', async (route) => {
    const pathname = new URL(route.request().url()).pathname
    const method = route.request().method()
    if (pathname.endsWith('/settings')) {
      if (method === 'PUT') {
        expect(route.request().postDataJSON()).toEqual({ parakeetUrl: setup.parakeetUrl })
        configured = true
      }
      return route.fulfill({ json: { ...setup, configured, parakeetUrl: configured ? setup.parakeetUrl : '' } })
    }
    if (pathname.endsWith('/notes')) return route.fulfill({ json: [entry, { id: 'prior', path: 'Meetings/2026/10/2026-10-19 Meeting.md', startedAt: '2026-10-19T13:00:00.000Z' }] })
    if (pathname.endsWith(`/notes/${entry.id}`)) {
      if (method === 'PUT') {
        expect(route.request().postDataJSON().revision).toBe(revision)
        markdown = route.request().postDataJSON().markdown
        return route.fulfill({ json: { revision: ++revision } })
      }
      return route.fulfill({ json: { ...entry, markdown, revision } })
    }
    if (pathname.endsWith('/test')) return route.fulfill({ json: ['Parakeet'].map(service => ({ service, ok: true })) })
    if (pathname.endsWith('/preview')) {
      const { audio, mimeType, identifySpeaker } = route.request().postDataJSON()
      expect(mimeType).toBe('audio/wav')
      const wav = Buffer.from(audio, 'base64')
      expect(wav.subarray(0, 4).toString()).toBe('RIFF')
      if (receivedFullClip) return route.fulfill({ json: [] })
      const seconds = wav.readUInt32LE(40) / (2 * 16000)
      if (seconds < 8) return route.fulfill({ json: [{ start: 0, text: seconds < 2 ? 'Let’s ship' : 'Let’s ship the dashboard' }] })
      expect(identifySpeaker).toBe(true)
      receivedFullClip = true
      return route.fulfill({ json: [
        { start: 0, speaker: 'Jakob', text: 'Let’s ship the dashboard on Friday. I’ll update the release notes.' },
        { start: 5, text: 'Can you also include the mobile screenshots?' },
      ] })
    }
    if (pathname.endsWith('/ask')) {
      const payload = route.request().postDataJSON()
      expect(payload.transcript).toContain('Thursday')
      askRequests.push(payload)
      const answer = String(payload.question).includes('decided')
        ? 'So far nothing is recorded as decided; Thursday was mentioned for the dashboard.'
        : 'Jakob ships the dashboard; Maya updates the release notes.'
      return route.fulfill({ json: { answer } })
    }
    if (method === 'GET' && pathname.includes('/attachments/')) {
      return route.fulfill({ contentType: 'image/png', body: Buffer.from(screenshotPngBase64, 'base64') })
    }
    if (pathname.endsWith('/attachments') && method === 'POST') {
      const payload = route.request().postDataJSON()
      attachRequests.push(payload)
      if (attachRequests.length === 1) {
        await rejectFirstUpload.promise
        return route.fulfill({ status: 503, json: { error: 'Could not upload the screenshots.' } })
      }
      return route.fulfill({ json: payload.attachments.map((item: { id: string; name: string; mimeType: string; data: string }) => ({
        id: item.id, name: item.name, mimeType: item.mimeType, size: Buffer.from(item.data, 'base64').length,
      })) })
    }
    if (pathname.endsWith('/audio')) {
      const payload = route.request().postDataJSON()
      expect(payload.audio.length).toBeGreaterThan(0)
      uploaded += Buffer.from(payload.audio, 'base64').length
      return route.fulfill({ json: job() })
    }
    if (pathname.endsWith('/submit')) {
      const review = route.request().postDataJSON()
      expect(review).toMatchObject({ complete: true, autoSave: false })
      transcript = review.transcript
      stage = 'reviewing'
      return route.fulfill({ json: job() })
    }
    if (pathname.endsWith('/save')) {
      transcript = route.request().postDataJSON().transcript
      stage = 'summarizing'
      return route.fulfill({ json: job() })
    }
    if (stage === 'summarizing' && finishSummary && method === 'GET') stage = 'complete'
    return route.fulfill({ json: !uploaded && method === 'GET' ? null : job() })
  })
  await page.goto('/src/e2e-fixtures/index.html')
  await page.evaluate(() => import('/src/e2e-fixtures/meeting-recording.tsx'))
  const button = page.getByRole('button', { name: 'Record meeting', exact: true })
  await expect(page.getByLabel('Parakeet URL')).toBeVisible()
  await expect(button).toHaveCount(0)
  await page.getByLabel('Parakeet URL').fill(setup.parakeetUrl)
  await page.getByRole('button', { name: 'Save meeting settings' }).click()
  await expect(button).toBeVisible()
  await page.getByRole('button', { name: 'Test connections' }).click()
  await expect(page.getByText('Parakeet · Connected')).toBeVisible()
  await button.click()
  await expect.poll(() => visible).toBe(true)
  await expect.poll(() => chatVisible).toBe(true)
  const chatWindow = chatFloating!.getByRole('main', { name: 'Meeting chat window' })
  await expect(chatWindow).toBeVisible()
  const chat = chatFloating!.getByRole('complementary', { name: 'Meeting chat' })
  await expect(chat).toBeVisible()
  const dialog = floating!.getByRole('main', { name: 'Meeting recorder window' })
  await expect(dialog).toBeVisible()
  const draftWords = await dialog.evaluateHandle(element => {
    const values: string[] = []
    new MutationObserver(() => {
      const text = element.querySelector('[aria-label="Transcribing now"] p')?.textContent
      if (text && text !== values.at(-1)) values.push(text)
    }).observe(element, { childList: true, characterData: true, subtree: true })
    return values
  })
  captureReady.resolve()
  const draft = dialog.getByLabel('Transcribing now')
  await expect(draft.locator('p')).toHaveText('Let’s ship the dashboard')
  expect(await draftWords.evaluate(values => [...values])).toEqual(['Let’s', 'Let’s ship', 'Let’s ship the', 'Let’s ship the dashboard'])
  await expect(dialog.getByRole('textbox', { name: /Transcript at/ })).toHaveCount(0)
  await floating!.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/meeting-recorder-word-stream.png'), animations: 'disabled' })
  await expect(page.getByRole('dialog')).toHaveCount(0)
  await expect(page.getByLabel('Parakeet URL')).toBeEnabled()
  const header = dialog.locator('header')
  const hide = header.getByRole('button', { name: 'Hide recorder' })
  await expect(header.getByLabel('Recording duration')).toHaveText(/\d{2}:\d{2}:\d{2}/)
  await expect(hide).toBeVisible()
  await expect(dialog.getByRole('heading', { name: 'Meeting recorder' })).toHaveCount(0)
  await expect(dialog.locator('footer').getByRole('button', { name: /Hide/ })).toHaveCount(0)
  await expect(dialog.locator('footer').getByRole('button', { name: 'Stop recording' })).toBeVisible()
  await header.getByRole('heading', { name: 'Recording', exact: true }).click()
  await expect.poll(() => floating!.evaluate(() => (window as any).dragCalls)).toBe(1)
  await expect(dialog.getByRole('button', { name: /^(Minimize|Maximize|Close)$/ })).toHaveCount(0)
  const firstLine = dialog.getByRole('textbox', { name: 'Transcript at 00:00:00', exact: true })
  await expect(firstLine).toHaveValue(/ship the dashboard/, { timeout: 16_000 })
  await expect(draft).toHaveCount(0)
  await expect(dialog.getByLabel('Speaker at 00:00:00')).toHaveValue('Jakob')
  await firstLine.fill('Let’s ship the dashboard on Thursday. I’ll update the release notes.')
  await firstLine.evaluate((field: HTMLTextAreaElement) => {
    const splitAt = field.value.indexOf('I’ll')
    field.setSelectionRange(splitAt, splitAt)
  })
  await dialog.getByRole('button', { name: 'Split transcript at 00:00:00' }).click()
  await dialog.getByLabel('Speaker at 00:00:00').nth(1).fill('Maya')
  const speaker = dialog.getByRole('combobox', { name: 'Speaker at 00:00:05' })
  await speaker.fill('May')
  await expect(floating!.getByRole('option', { name: 'Maya' })).toBeVisible()
  await speaker.press('ArrowDown')
  await speaker.press('Enter')
  await expect(speaker).toHaveValue('Maya')
  await speaker.fill('Jakob')
  await hide.click()
  await expect.poll(() => visible).toBe(false)
  await expect.poll(() => floating!.evaluate(() => (window as any).dragCalls)).toBe(1)
  expect(uploaded).toBe(0)
  await page.getByRole('button', { name: 'View meeting recording' }).click()
  await expect.poll(() => visible).toBe(true)
  await expect(dialog.getByLabel('Speaker at 00:00:00').nth(1)).toHaveValue('Maya')
  await floating!.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/meeting-recorder-floating-desktop.png'), animations: 'disabled' })
  const dropArea = dialog.getByRole('button', { name: 'Drop or paste screenshots' })
  await expect(dropArea).toBeVisible()
  expect((await dropArea.boundingBox())!.x).toBeLessThan((await dialog.getByRole('button', { name: 'Stop recording' }).boundingBox())!.x)
  await dropArea.evaluate((element, base64) => {
    const dataTransfer = new DataTransfer()
    const bytes = Uint8Array.from(atob(base64), character => character.charCodeAt(0))
    dataTransfer.items.add(new File([bytes], 'screen.png', { type: 'image/png' }))
    element.dispatchEvent(new DragEvent('drop', { dataTransfer, bubbles: true, cancelable: true }))
  }, screenshotPngBase64)
  await expect(dialog.getByText('screen.png')).toBeVisible()
  if (browserName === 'chromium') {
    await context.grantPermissions(['clipboard-read', 'clipboard-write'], { origin: new URL(floating!.url()).origin })
    await floating!.bringToFront()
    await floating!.evaluate(async () => {
      const canvas = document.createElement('canvas')
      const png = await new Promise<Blob>((resolve, reject) => {
        canvas.toBlob(blob => blob ? resolve(blob) : reject(new Error('Could not create fixture PNG.')))
      })
      await navigator.clipboard.write([new ClipboardItem({ 'image/png': png })])
      if (document.activeElement instanceof HTMLElement) document.activeElement.blur()
    })
    await floating!.keyboard.press('ControlOrMeta+V')
  } else {
    await floating!.evaluate(base64 => {
      const clipboardData = new DataTransfer()
      const bytes = Uint8Array.from(atob(base64), character => character.charCodeAt(0))
      clipboardData.items.add(new File([bytes], 'image.png', { type: 'image/png' }))
      document.body.dispatchEvent(new ClipboardEvent('paste', { clipboardData, bubbles: true, cancelable: true }))
    }, screenshotPngBase64)
  }
  await expect(dialog.getByRole('button', { name: 'Remove image.png' })).toBeVisible()
  await expect(dialog.getByText('Uploads when you stop recording')).toBeVisible()
  await expect(dialog.getByText('Uploading screenshots…')).toHaveCount(0)
  expect(attachRequests).toHaveLength(0)
  await floating!.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/meeting-recorder-screenshot-paste.png'), animations: 'disabled' })
  const chatToggle = header.getByRole('button', { name: 'Close meeting chat' })
  await expect(chatToggle).toHaveAttribute('aria-expanded', 'true')
  expect((await chatToggle.boundingBox())!.x).toBeLessThan((await hide.boundingBox())!.x)
  await expect.poll(() => chatVisible).toBe(true)
  await expect(dialog).toBeVisible()
  await expect(chat).toBeVisible()
  await chat.getByRole('button', { name: 'What was decided so far?' }).click()
  await expect(chat.getByText('So far nothing is recorded as decided; Thursday was mentioned for the dashboard.')).toBeVisible()
  expect(askRequests).toHaveLength(1)
  expect(askRequests[0]!.question).toBe('What was decided so far?')
  expect(askRequests[0]!.history).toEqual([])
  const composer = chat.getByTestId('chat-composer')
  const question = composer.getByRole('textbox', { name: 'Message' })
  await expect(question).toHaveAttribute('contenteditable', 'true')
  await expect(question).toHaveAttribute('enterkeyhint', 'send')
  await expect(chat.getByText('2 screenshots for meeting note')).toBeVisible()
  await expect(chat.getByText('Queued')).toBeVisible()
  await question.fill('Who agreed to do what?')
  await question.press('End')
  await question.press('Shift+Enter')
  await chatFloating!.keyboard.insertText('List the owners.')
  await expect.poll(() => question.innerText()).toContain('Who agreed to do what?\nList the owners.')
  expect(askRequests).toHaveLength(1)
  await question.press('Enter')
  await expect(chat.getByText('Jakob ships the dashboard; Maya updates the release notes.')).toBeVisible()
  await expect(chat.locator('[data-message-from="assistant"] p')).toHaveCount(2)
  await expect(question).toBeEmpty()
  expect(askRequests).toHaveLength(2)
  expect(askRequests[1]!.history).toEqual([
    { role: 'user', content: 'What was decided so far?' },
    { role: 'assistant', content: 'So far nothing is recorded as decided; Thursday was mentioned for the dashboard.' },
  ])
  await page.evaluate(() => document.documentElement.classList.add('dark'))
  await expect(chatFloating!.locator('html')).toHaveClass(/dark/)
  await question.fill('What do we still need to confirm before Thursday?')
  await expect.poll(() => chat.getByRole('log').evaluate(el => el.scrollHeight - el.clientHeight - el.scrollTop)).toBeLessThan(2)
  await chatFloating!.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/meeting-recorder-live-chat-window.png'), animations: 'disabled' })
  await question.fill('')
  await page.evaluate(() => document.documentElement.classList.remove('dark'))
  await expect(chatFloating!.locator('html')).not.toHaveClass(/dark/)
  await floating!.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/meeting-recorder-with-chat-window.png'), animations: 'disabled' })
  await page.route('**/api/voice/transcribe-audio', route => route.fulfill({ json: { text: 'Any open decisions?' } }))
  await composer.getByRole('button', { name: 'Voice input' }).click()
  const finish = composer.getByRole('button', { name: 'Finish dictation' })
  await expect(finish).toBeVisible()
  await chatFloating!.waitForTimeout(500) // Collect a decodable audio sample from the fixture oscillator.
  await finish.click()
  await expect(question).toContainText('Any open decisions?')
  expect(askRequests).toHaveLength(2)
  await chat.getByRole('button', { name: 'Minimize meeting chat' }).click()
  await expect.poll(() => chatVisible).toBe(false)
  await expect(dialog).toBeVisible()
  await dialog.getByRole('button', { name: 'Stop recording' }).click()
  const review = dialog.getByRole('textbox', { name: 'Transcript', exact: true })
  await expect(review).toHaveValue(/Jakob: .*Thursday.*Maya: I’ll update the release notes/s)
  const editedTranscript = (await review.inputValue()).replace('Thursday', 'Friday after design review')
  if (browserName === 'chromium') {
    await floating!.bringToFront()
    await floating!.evaluate(text => navigator.clipboard.writeText(text), editedTranscript)
    await review.press('ControlOrMeta+A')
    await review.press('ControlOrMeta+V')
  } else {
    await review.fill(editedTranscript)
  }
  await expect(review).toHaveValue(editedTranscript)
  await expect.poll(() => attachRequests.length).toBe(1)
  expect(attachRequests[0]!.attachments).toMatchObject([
    { name: 'screen.png', mimeType: 'image/png', data: screenshotPngBase64 },
    { name: 'image.png', mimeType: 'image/png', data: expect.any(String) },
  ])
  const save = dialog.getByRole('button', { name: 'Summarize and save' })
  await expect(dialog.getByText('Uploading screenshots…')).toBeVisible()
  await expect(save).toBeDisabled()
  rejectFirstUpload.resolve()
  await expect(dialog.getByRole('alert')).toHaveText('Could not upload the screenshots.')
  await expect(dialog.getByText('Uploading screenshots…')).toHaveCount(0)
  await expect(save).toBeDisabled()
  await dialog.getByRole('button', { name: 'Retry upload' }).click()
  await expect(save).toBeEnabled()
  expect(attachRequests).toEqual([attachRequests[0], attachRequests[0]])
  await floating!.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/meeting-recorder-review.png'), animations: 'disabled' })
  await save.click()
  await expect(dialog.getByText('Summarizing meeting')).toBeVisible()
  await expect(header.getByLabel('Summarizing meeting elapsed time')).toHaveText(/00:00:0[1-9]/)
  await expect(dialog.getByLabel('Submitted transcript')).toHaveText(editedTranscript)
  const duration = await header.getByLabel('Recording duration').innerText()
  await floating!.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/meeting-recorder-summary-timer.png'), animations: 'disabled' })
  expect(transcript).toBe(editedTranscript)
  finishSummary = true
  await expect(dialog.getByText('Saved to Memory')).toBeVisible({ timeout: 15_000 })
  await expect(header.getByLabel('Recording duration')).toHaveText(duration)
  await dialog.getByRole('button', { name: 'Open in Memory' }).click()
  await expect(page).toHaveURL(/\/memory\?meeting=meeting-fixture$/)
  await expect(page.getByRole('tab', { name: 'Meetings', exact: true })).toHaveAttribute('aria-selected', 'true')
  await expect(page.getByRole('heading', { name: 'Release planning' })).toBeVisible()
  await expect(page.getByAltText('screen.png')).toBeVisible()
  const expand = page.getByRole('button', { name: 'Expand image screen.png' })
  await expand.click()
  await expect(page.getByRole('dialog', { name: 'screen.png' })).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(expand).toBeFocused()
  await expect(page.getByRole('navigation', { name: 'Meeting folders' }).getByText('November')).toBeVisible()
  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/memory-meetings.png'), animations: 'disabled' })
  await page.getByRole('button', { name: 'Edit', exact: true }).click()
  await page.getByRole('textbox', { name: 'Meeting Markdown' }).fill('# Updated release planning')
  await page.getByRole('button', { name: 'Save', exact: true }).click()
  await expect(page.getByRole('heading', { name: 'Updated release planning' })).toBeVisible()
  expect(markdown).toBe('# Updated release planning')
  await page.setViewportSize({ width: 390, height: 844 })
  await expect(page.getByRole('heading', { name: 'Updated release planning' })).toBeVisible()
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(390)
})

test('Android foreground recorder shows speech and preserves edits on a narrow screen', async ({ page }) => {
  await page.setViewportSize({ width: 393, height: 851 })
  await page.addInitScript(() => {
    const size = 32
    const frame = [0xff, 0xf1, 0x58, 0x40, size >> 3, ((size & 7) << 5) | 31, 0xfc, ...Array(size - 7).fill(0)]
    const audio = String.fromCharCode(...frame).repeat(188)
    let phase = 'idle'
    let id = ''
    let startedAt = 0
    Object.assign(window, {
      androidBridge: {},
      Capacitor: {
        PluginHeaders: [{ name: 'MeetingRecorder', methods: ['start', 'state', 'read', 'stop', 'discard'].map(name => ({ name, rtype: 'promise' })) }],
        async nativePromise(_plugin: string, method: string, options: { id: string; offset: number; length: number }) {
          if (method === 'start') { id = options.id; startedAt = Date.now(); phase = 'recording' }
          if (method === 'stop') phase = 'ready'
          if (method === 'discard') phase = 'idle'
          if (method === 'state') {
            const recorded = phase === 'recording' ? Math.floor((Date.now() - startedAt) / 20) * size : audio.length
            return { phase, id, startedAt, size: Math.min(recorded, audio.length), mimeType: 'audio/aac' }
          }
          if (method === 'read') return { audio: btoa(audio.slice(options.offset, options.offset + options.length)) }
        },
      },
    })
  })
  let draft = ''
  let uploadedBytes = 0
  let stage = 'uploading'
  await page.route('**/api/meeting-recordings/**', route => {
    const url = new URL(route.request().url()).pathname
    const method = route.request().method()
    if (url.endsWith('/settings')) return route.fulfill({ json: setup })
    if (url.endsWith('/preview')) {
      const { audio, mimeType } = route.request().postDataJSON()
      expect(mimeType).toBe('audio/aac')
      const text = Buffer.from(audio, 'base64').length < 188 * 32 ? 'I can confirm' : 'I can confirm the timeline with design.'
      return route.fulfill({ json: [{ start: 2, text }] })
    }
    if (url.endsWith('/ask')) {
      expect(route.request().postDataJSON().transcript).toContain('I can confirm')
      return route.fulfill({ json: { answer: 'Maya bestätigt die Timeline mit Design.' } })
    }
    if (url.endsWith('/attachments') && route.request().method() === 'POST') {
      const payload = route.request().postDataJSON()
      return route.fulfill({ json: payload.attachments.map((item: { id: string; name: string; mimeType: string; data: string }) => ({
        id: item.id, name: item.name, mimeType: item.mimeType, size: Buffer.from(item.data, 'base64').length,
      })) })
    }
    if (url.endsWith('/audio')) uploadedBytes += Buffer.from(route.request().postDataJSON().audio, 'base64').length
    if (url.endsWith('/submit')) {
      const review = route.request().postDataJSON()
      expect(review).toMatchObject({ complete: true, autoSave: false })
      draft = review.transcript
      stage = 'reviewing'
    }
    if (url.endsWith('/save')) {
      draft = route.request().postDataJSON().transcript
      stage = 'complete'
    }
    return route.fulfill({ json: method === 'GET' && !uploadedBytes ? null : { id: 'android-fixture', startedAt: '2026-11-28T09:00:00.000Z', uploadedBytes, stage,
      ...(stage === 'reviewing' ? { transcript: draft } : {}),
      ...(stage === 'complete' ? { notePath: 'Meetings/2026/11/2026-11-28 Meeting.md', noteUrl: '/memory?meeting=android-fixture' } : {}) } })
  })
  await page.goto('/src/e2e-fixtures/index.html')
  await page.evaluate(() => import('/src/e2e-fixtures/meeting-recording.tsx'))
  await page.getByRole('button', { name: 'Record meeting', exact: true }).click()
  const dialog = page.getByRole('dialog', { name: 'Meeting recorder' })
  const androidChat = dialog.getByRole('complementary', { name: 'Meeting chat' })
  await expect(androidChat).toBeVisible()
  const header = dialog.locator('header')
  const hide = header.getByRole('button', { name: 'Hide recorder' })
  await expect(header.getByRole('heading', { name: 'Meeting recorder' })).toHaveClass(/sr-only/)
  await expect(header.getByLabel('Recording duration')).toHaveText(/\d{2}:\d{2}:\d{2}/)
  await expect(hide).toBeVisible()
  await expect(dialog.getByRole('button', { name: 'Close', exact: true })).toHaveCount(0)
  await expect(dialog.getByLabel('Transcribing now').locator('p')).toHaveText('I can confirm')
  await dialog.getByLabel('Speaker at 00:00:02').fill('Maya')
  await expect(dialog.getByRole('button', { name: 'Stop recording' })).toBeInViewport()
  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/meeting-recorder-live-android.png'), animations: 'disabled' })
  await hide.click()
  await expect(dialog).toHaveCount(0)
  await page.getByRole('button', { name: 'View meeting recording' }).click()
  await expect(dialog.getByLabel('Speaker at 00:00:02')).toHaveValue('Maya')
  await dialog.locator('input[type="file"][aria-label="Add screenshots to this meeting"]').setInputFiles({
    name: 'timeline.png', mimeType: 'image/png', buffer: Buffer.from(screenshotPngBase64, 'base64'),
  })
  await expect(dialog.getByText('timeline.png')).toBeVisible()
  await expect(androidChat).toBeVisible()
  const mobileQuestion = androidChat.getByTestId('chat-composer').getByRole('textbox', { name: 'Message' })
  await expect(mobileQuestion).toHaveAttribute('enterkeyhint', 'enter')
  await expect(androidChat.getByRole('button', { name: 'Meeting privacy' })).toBeInViewport({ ratio: 1 })
  await mobileQuestion.fill('Wer bestätigt die Timeline?')
  await androidChat.getByRole('button', { name: 'Send message' }).click()
  await expect(androidChat.getByText('Maya bestätigt die Timeline mit Design.')).toBeVisible()
  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/meeting-recorder-live-chat-android.png'), animations: 'disabled' })
  await androidChat.getByRole('button', { name: 'Close meeting chat' }).click()
  await expect(androidChat).toHaveCount(0)
  await header.getByRole('button', { name: 'Ask about this meeting' }).click()
  await expect(androidChat).toBeVisible()
  await dialog.getByRole('button', { name: 'Stop recording' }).click()
  const review = dialog.getByRole('textbox', { name: 'Transcript', exact: true })
  await expect(review).toHaveValue('[00:00:02] Maya: I can confirm the timeline with design.')
  await review.fill('[00:00:02] Maya: Design will confirm the timeline on Friday.')
  await dialog.getByRole('button', { name: 'Summarize and save' }).click()
  await expect(dialog.getByText('Saved to Memory')).toBeVisible()
  expect(draft).toBe('[00:00:02] Maya: Design will confirm the timeline on Friday.')
})


test('a long transcript scrolls inside the floating recorder', async ({ page }) => {
  await page.setViewportSize({ width: 620, height: 480 })
  await page.addInitScript(() => {
    window.jaitMeetingWindow = {
      send: async message => {
        if ((message as { type: string }).type === 'ready') document.body.dataset.meetingWindowReady = 'true'
      },
      startDrag: async () => {},
    }
  })
  await page.goto('/src/e2e-fixtures/index.html')
  await page.evaluate(() => import('/src/e2e-fixtures/meeting-recording.tsx'))
  await expect(page.locator('body')).toHaveAttribute('data-meeting-window-ready', 'true')
  const rows = [
    ['Maya', 'The team has finished the dashboard accessibility pass.'],
    ['Jakob', 'Let’s include the mobile screenshots in the release notes.'],
    ['Maya', 'I’ll verify the layout on a narrow screen this afternoon.'],
    ['Jakob', 'We can send the final draft to the team on Thursday.'],
    ['Maya', 'I’ll post the review link once the screenshots are ready.'],
    ['Jakob', 'Let’s keep Monday’s check-in to fifteen minutes.'],
    ['Maya', 'I’ll add the deployment status to the agenda.'],
    ['Jakob', 'Thanks. We’ll pick up the remaining items next week.'],
  ].map(([speaker, text], index) => ({ id: String(index), start: index * 45, speaker, text }))
  const publish = (lines: typeof rows, overrides: Record<string, unknown> = {}) => page.evaluate(([lines, overrides]) => {
    window.dispatchEvent(new CustomEvent('jait:meeting-window', { detail: {
      type: 'state', dark: false, state: {
        configured: true, phase: 'recording', seconds: 332,
        transcript: { lines, queued: 0, hasGap: false }, suggestedSpeakerLabels: [],
        job: null, pending: false, error: '', saving: false, review: '',
        ...overrides,
      },
    } }))
  }, [lines, overrides] as const)
  await publish(rows.slice(0, -1))
  const region = page.getByRole('region', { name: 'Transcript', exact: true })
  const position = () => region.evaluate(el => ({ top: el.scrollTop, overflow: el.scrollHeight - el.clientHeight }))
  await expect.poll(async () => (await position()).top).toBeGreaterThan(0)
  const { top, overflow } = await position()
  expect(Math.abs(top - overflow)).toBeLessThan(2)
  await expect(page.getByRole('heading', { name: 'Live transcript' })).toHaveCount(0)
  await expect(page.locator('header')).toBeInViewport()
  await expect(page.getByRole('button', { name: 'Stop recording' })).toBeInViewport()
  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/meeting-recorder-scroll.png'), animations: 'disabled' })
  await region.hover()
  await page.mouse.wheel(0, -2000)
  await expect.poll(async () => (await position()).top).toBe(0)
  await expect(region.getByRole('textbox', { name: 'Transcript at 00:00:00', exact: true })).toBeInViewport()
  await publish(rows)
  await expect(region.getByRole('textbox', { name: 'Transcript at 00:05:15', exact: true })).toHaveCount(1)
  expect((await position()).top).toBe(0)
  const chatToggle = page.getByRole('button', { name: /Ask about this meeting|Close meeting chat/ })
  await chatToggle.click()
  await publish(rows, { chatOpen: true })
  await expect(chatToggle).toHaveAttribute('aria-expanded', 'true')
  // In the floating recorder the chat lives in its own attached window, not docked inside this one.
  await expect(page.getByRole('complementary', { name: 'Meeting chat' })).toHaveCount(0)
  await publish(rows, { chatOpen: false })
  await expect(chatToggle).toHaveAttribute('aria-expanded', 'false')
})

test('uses the chat provider without a separate summary endpoint', async ({ page }) => {
  await page.route('**/api/meeting-recordings/**', route => route.fulfill({ json: route.request().url().endsWith('/settings') ? setup : null }))
  await page.goto('/src/e2e-fixtures/index.html')
  await page.evaluate(() => import('/src/e2e-fixtures/meeting-recording.tsx'))
  await expect(page.getByText(/Your chat provider \(Codex\)/)).toBeVisible()
  await expect(page.getByLabel('Parakeet URL')).toHaveValue(setup.parakeetUrl)
  await expect(page.getByRole('button', { name: 'Load models' })).toHaveCount(0)
  await page.getByText('Meeting recording', { exact: true }).first().locator('../..').screenshot({ path: path.resolve(__dirname, '../../.jait/shots/meeting-provider.png') })
})

test('manages the voice profile in Memory biometric data', async ({ page }) => {
  await page.setViewportSize({ width: 1180, height: 900 })
  let settings = { ...setup, dictationVoiceLabel: '', voiceProfileSamples: 0 }
  await page.addInitScript(() => localStorage.setItem('jait-auth-token', 'fixture-token'))
  await page.route('**/api/auth/me', route => route.fulfill({ json: { id: 'meeting-fixture', username: 'Jakob' } }))
  await page.route('**/api/auth/settings', route => route.fulfill({ json: {} }))
  await page.route('**/api/reminders?**', route => route.fulfill({ json: { reminders: [], projects: [], threads: [] } }))
  await page.route('**/api/secrets', route => route.fulfill({ json: { secrets: [] } }))
  await page.route('**/api/meeting-recordings/**', async route => {
    const request = route.request()
    if (request.url().endsWith('/speaker-profiles')) return route.fulfill({ json: [] })
    if (request.url().endsWith('/settings')) {
      if (request.method() === 'PATCH') {
        const { dictationVoiceLabel } = request.postDataJSON()
        expect(request.postDataJSON()).toEqual({ dictationVoiceLabel })
        settings.dictationVoiceLabel = dictationVoiceLabel
      }
      return route.fulfill({ json: settings })
    }
    return route.fulfill({ json: null })
  })
  async function openBiometricData() {
    await page.goto('/src/e2e-fixtures/index.html?memory')
    await page.evaluate(() => import('/src/e2e-fixtures/meeting-recording.tsx'))
    await page.getByRole('tab', { name: 'Biometric data' }).click()
  }
  await openBiometricData()
  const profile = page.getByRole('region', { name: 'Voice profile', exact: true })
  const name = profile.getByRole('textbox', { name: 'Your speaker name' })
  const save = profile.getByRole('button', { name: 'Save voice profile' })
  await expect(profile.getByText('Off', { exact: true })).toBeVisible()
  await expect(save).toBeDisabled()
  await name.fill('Jakob')
  await name.press('Enter')
  await expect(profile.getByText(/0 of 3 dictations accepted/)).toBeVisible()
  settings.voiceProfileSamples = 3
  await profile.getByRole('button', { name: 'Refresh progress' }).click()
  await expect(profile.getByText(/Ready · 3 accepted dictations/)).toBeVisible()
  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/memory-voice-profile.png'), animations: 'disabled' })
  for (const width of [390, 320]) {
    await page.setViewportSize({ width, height: 844 })
    await openBiometricData()
    await expect(profile.getByRole('button', { name: 'Remove voice profile' })).toBeInViewport()
    expect(await profile.evaluate(element => element.scrollWidth)).toBeLessThanOrEqual((await profile.boundingBox())!.width)
  }
  await profile.getByRole('button', { name: 'Remove voice profile' }).click()
  await expect(profile.getByText('Off', { exact: true })).toBeVisible()
  await expect(name).toHaveValue('')
})

test('asks for a meeting speaker name when returning to Jait', async ({ page }) => {
  const id = 'a28ea1ce-f7a1-4efb-acae-c296974a285d'
  let enabled = false
  let profiles: { id: string; name: string | null; recordedAt: string; start: number }[] = []
  await page.addInitScript(() => localStorage.setItem('jait-auth-token', 'fixture-token'))
  await page.route('**/api/auth/me', route => route.fulfill({ json: { id: 'meeting-fixture', username: 'Jakob' } }))
  await page.route('**/api/auth/settings', route => route.fulfill({ json: {} }))
  await page.route('**/api/reminders?**', route => route.fulfill({ json: { reminders: [], projects: [], threads: [] } }))
  await page.route('**/api/meeting-recordings/**', route => {
    const request = route.request()
    const routePath = new URL(request.url()).pathname
    if (routePath.endsWith('/collection')) enabled = request.postDataJSON().enabled
    if (routePath.endsWith('/settings') || routePath.endsWith('/collection')) {
      return route.fulfill({ json: { ...setup, learnMeetingVoices: enabled, dictationVoiceLabel: 'Jakob', voiceProfileSamples: 4 } })
    }
    if (routePath.endsWith('/speaker-profiles')) return route.fulfill({ json: profiles })
    if (routePath.endsWith('/sample')) {
      const wav = Buffer.alloc(128_044)
      wav.write('RIFF', 0)
      wav.writeUInt32LE(wav.length - 8, 4)
      wav.write('WAVEfmt ', 8)
      wav.writeUInt32LE(16, 16)
      wav.writeUInt16LE(1, 20)
      wav.writeUInt16LE(1, 22)
      wav.writeUInt32LE(16_000, 24)
      wav.writeUInt32LE(32_000, 28)
      wav.writeUInt16LE(2, 32)
      wav.writeUInt16LE(16, 34)
      wav.write('data', 36)
      wav.writeUInt32LE(wav.length - 44, 40)
      return route.fulfill({ contentType: 'audio/wav', body: wav })
    }
    if (routePath.endsWith(id)) {
      if (request.method() === 'DELETE') profiles = []
      if (request.method() === 'PATCH') profiles[0]!.name = request.postDataJSON().name
      return route.fulfill({ json: { ok: true } })
    }
    return route.fulfill({ json: null })
  })

  async function openFixture(memory = false) {
    await page.goto(`/src/e2e-fixtures/index.html${memory ? '?memory' : ''}`)
    await page.evaluate(() => import('/src/e2e-fixtures/meeting-recording.tsx'))
    if (memory) await page.getByRole('tab', { name: 'Biometric data' }).click()
  }

  await page.setViewportSize({ width: 1180, height: 900 })
  await openFixture(true)
  await page.getByRole('button', { name: 'Turn on collection' }).click()
  await expect(page.getByRole('button', { name: 'Turn off collection' })).toBeVisible()
  profiles = [{ id, name: null, recordedAt: '2026-12-08T10:00:00.000Z', start: 153 }]
  await openFixture()
  const dialog = page.getByRole('dialog', { name: 'Who is speaking?' })
  await dialog.getByRole('button', { name: 'Load audio excerpt' }).click()
  const audio = dialog.locator('audio')
  await expect.poll(() => audio.evaluate((element: HTMLAudioElement) => element.duration)).toBe(4)
  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/meeting-voice-name-prompt.png'), animations: 'disabled' })
  await dialog.getByRole('button', { name: 'Later', exact: true }).click()
  await expect(dialog).toHaveCount(0)
  await page.evaluate(() => window.dispatchEvent(new Event('focus')))
  await expect(dialog).toHaveCount(0)
  for (const width of [390, 320]) {
    await page.setViewportSize({ width, height: 780 })
    await openFixture()
    await expect(dialog).toBeVisible()
    expect(await dialog.evaluate(element => element.scrollWidth)).toBeLessThanOrEqual((await dialog.boundingBox())!.width)
    await expect(dialog.getByRole('button', { name: 'Later', exact: true })).toBeInViewport()
  }
  await dialog.getByRole('textbox', { name: 'Speaker name' }).fill('Maya')
  await dialog.getByRole('button', { name: 'Save name' }).click()
  await expect(dialog).toHaveCount(0)
  await page.setViewportSize({ width: 1180, height: 900 })
  await openFixture(true)
  const region = page.getByRole('region', { name: 'Meeting voice profiles' })
  await expect(region.getByRole('textbox', { name: 'Speaker name' })).toHaveValue('Maya')
  await region.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/memory-meeting-voice-profiles.png'), animations: 'disabled' })
  await region.getByRole('button', { name: 'Delete profile' }).click()
  await expect(region.getByRole('textbox', { name: 'Speaker name' })).toHaveCount(0)
})
