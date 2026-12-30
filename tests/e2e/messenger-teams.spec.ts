import path from 'node:path'
import { mkdirSync, readFileSync } from 'node:fs'
import { expect, test, type Page } from '@playwright/test'
import type { MessengerMessage } from '@jait/shared'

test.use({ screenshot: 'off' })

const base = { encrypted: false, unableToDecrypt: false, pending: false, failed: false, reactions: [] as any[] }

/**
 * Team platforms arrive as a Matrix space (the team) plus channel rooms. The
 * page must group channels under their team and open channels with a
 * channel-flavoured header, while plain chats keep the normal transcript.
 */
async function mount(page: Page, roomId = '!general:test', service = 'Slack', earlier?: Promise<void>, additionalMessages: MessengerMessage[] = [], media = new Map<string, Buffer>()) {
  const calls: any[] = []
  const snapshot = {
    status: 'ready', error: null, notifications: false, assistantAccess: false, hasEarlier: !!earlier,
    session: { homeserver: 'https://matrix.test', userId: '@alice:test', deviceId: 'A' },
    rooms: [
      { id: '!eng:test', name: 'Engineering', membership: 'join', unread: 0, encrypted: false, service, network: 'Acme', timestamp: 1, preview: 'Team', kind: 'team' },
      { id: '!general:test', name: 'general', membership: 'join', unread: 2, encrypted: false, service, network: 'Acme', team: 'Engineering', kind: 'channel', topic: 'Team-wide announcements', timestamp: 2, preview: 'Deploy done' },
      { id: '!random:test', name: 'random', membership: 'join', unread: 0, encrypted: false, service, network: 'Acme', team: 'Engineering', kind: 'channel', timestamp: 3, preview: 'Meme of the day' },
      { id: '!bob:test', name: 'Bob', membership: 'join', unread: 0, encrypted: true, service: roomId === '!bob:test' ? service : 'WhatsApp', network: '', timestamp: 4, preview: 'Hello', kind: 'chat' },
    ],
    mentionMembers: service === 'Teams' && roomId === '!general:test' ? [{ userId: '@carol:test', name: 'Carol Chen' }] : undefined,
    messagesByRoom: {
      '!general:test': [
        { ...base, id: '$g1', sender: 'Carol', body: 'Deploy done', own: false, timestamp: Date.now() - 3_600_000 },
        { ...base, id: '$g2', sender: 'Alice', body: 'Nice work @channel', own: true, timestamp: Date.now() - 1_800_000 },
        ...(roomId === '!general:test' ? additionalMessages : []),
      ],
      '!random:test': [
        { ...base, id: '$r1', sender: 'Dan', body: 'Meme of the day', own: false, timestamp: Date.now() - 600_000 },
      ],
      '!bob:test': [
        { ...base, id: '$b1', sender: 'Bob', body: 'Plain chat message', own: false, timestamp: Date.now() - 60_000 },
        ...(roomId === '!bob:test' ? additionalMessages : []),
      ],
    },
  }
  await page.route('**/api/messenger**', async route => {
    const url = new URL(route.request().url())
    if (url.pathname.endsWith('/command')) {
      const command = route.request().postDataJSON()
      calls.push(command)
      if (command.action === 'earlier' && earlier) await earlier
      return route.fulfill({ json: command.action === 'send' ? { eventId: '$sent' } : { ok: true } })
    }
    if (url.pathname.endsWith('/search')) return route.fulfill({ json: { results: [] } })
    if (url.pathname.endsWith('/media') && media.has(route.request().postDataJSON().url)) {
      return route.fulfill({ json: { data: media.get(route.request().postDataJSON().url)!.toString('base64') } })
    }
    if (url.pathname.endsWith('/media')) return route.fulfill({ json: { data: 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+aZksAAAAASUVORK5CYII=' } })
    return route.fulfill({ json: { snapshot: { ...snapshot, messages: snapshot.messagesByRoom[roomId as '!general:test'] ?? [], selectedRoomId: roomId } } })
  })
  await page.goto('/src/e2e-fixtures/messenger-gateway.html?roomId=' + encodeURIComponent(roomId), { waitUntil: 'domcontentloaded' })
  return calls
}

test('Teams and Matrix status checks animate while pending', async ({ page }) => {
  await mount(page, '!general:test', 'Teams')
  const bridge = Promise.withResolvers<void>()
  const presence = Promise.withResolvers<void>()
  await page.route('**/api/messenger/bridge-status', async route => {
    await bridge.promise
    await route.fulfill({ json: { bridges: [] } })
  })
  await page.route('**/api/messenger/presence', async route => {
    await presence.promise
    await route.fulfill({ json: { state: 'online', keep: true } })
  })

  await page.getByRole('button', { name: 'Teams: Connected' }).click()
  const teamsStatus = page.getByRole('region', { name: 'Teams connection' }).getByRole('status')
  const matrixStatus = page.getByRole('status').filter({ hasText: 'Loading your Matrix status…' })
  await expect(teamsStatus).toHaveText('Checking Teams connection…')
  const teamsDot = teamsStatus.locator('.loading-indicator > span').first()
  const matrixDot = matrixStatus.locator('.loading-indicator > span').first()
  await expect(teamsDot).toHaveCSS('animation-name', 'loading-indicator-pulse')
  await expect(matrixDot).toHaveCSS('animation-name', 'loading-indicator-pulse')

  const shots = path.resolve(__dirname, '../../.jait/shots')
  mkdirSync(shots, { recursive: true })
  await page.getByRole('dialog').filter({ has: teamsStatus }).screenshot({
    path: path.join(shots, 'messenger-teams-loading.png'),
  })

  await page.emulateMedia({ reducedMotion: 'reduce' })
  await expect(teamsDot).toHaveCSS('animation-name', 'none')
  await expect(matrixDot).toHaveCSS('animation-name', 'none')

  bridge.resolve()
  presence.resolve()
  await expect(teamsStatus).toHaveCount(0)
  await expect(matrixStatus).toHaveCount(0)
  await expect(page.getByRole('alert')).toHaveText('No Teams connection status was returned.')
  await expect(page.getByRole('switch', { name: 'Keep this status' })).toBeChecked()
})

test('Teams group their channels and a channel opens with a channel header', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 })
  await mount(page)

  // The team is a section header with a channel count, not a flat conversation.
  const team = page.getByRole('button', { name: 'Team Engineering' })
  await expect(team).toBeVisible()
  await expect(team).toHaveAttribute('aria-expanded', 'true')
  await expect(team).toContainText('2 channels')
  await expect(team.getByText('2', { exact: true })).toBeVisible() // unread total of #general
  const section = page.locator('[data-team-section="Engineering"]')
  await expect(section.locator('[data-room-kind="channel"]')).toHaveCount(2)
  await expect(page.getByRole('group', { name: 'Conversation general' })).toContainText('#general')
  await expect(page.getByRole('group', { name: 'Conversation random' })).toContainText('#random')

  // Opening a channel shows channel identity and Slack-style messages.
  await page.getByRole('group', { name: 'Conversation general' }).getByRole('button').first().click()
  await expect(page.getByRole('heading', { name: '#general' })).toBeVisible()
  await expect(page.locator('main').getByText('Engineering · Slack')).toBeVisible()
  await expect(page.locator('[data-channel-topic]')).toHaveText('Team-wide announcements')
  await expect(page.getByRole('log', { name: 'Messages' })).toContainText('Deploy done')
  await expect(page.locator('[data-messenger-bubble][data-message-style="channel"]')).toHaveCount(2)
  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/messenger-channel.png') })
})

test('Team sections collapse while plain chats keep the normal transcript', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 })
  await mount(page, '!bob:test')

  await page.getByRole('button', { name: 'Team Engineering' }).click()
  await expect(page.getByRole('button', { name: 'Team Engineering' })).toHaveAttribute('aria-expanded', 'false')
  await expect(page.locator('[data-team-section="Engineering"] [data-room-kind="channel"]')).toHaveCount(0)
  // Chats are not swallowed by the team grouping.
  await expect(page.getByRole('group', { name: 'Conversation Bob' })).toBeVisible()
  await expect(page.getByRole('group', { name: 'Conversation Bob' })).toHaveAttribute('data-room-kind', 'chat')

  // A plain chat keeps the WhatsApp-style bubbles.
  await page.getByRole('group', { name: 'Conversation Bob' }).getByRole('button').first().click()
  await expect(page.getByRole('log', { name: 'Messages' })).toContainText('Plain chat message')
  await expect(page.locator('[data-messenger-bubble][data-message-style="chat"]')).toHaveCount(1)
  await expect(page.getByRole('heading', { name: 'Bob' })).toBeVisible()
  await expect(page.locator('[data-channel-topic]')).toHaveCount(0)
})


test('Teams can be filtered separately from WhatsApp', async ({ page }) => {
  await mount(page, '!general:test', 'Teams')
  const filters = page.getByRole('group', { name: 'Filter conversations' })
  await expect(filters.getByRole('button', { name: 'WhatsApp', exact: true })).toBeVisible()
  await filters.getByRole('button', { name: 'Teams', exact: true }).click()
  await expect(filters.getByRole('button', { name: 'Teams', exact: true })).toHaveAttribute('aria-pressed', 'true')
  await expect(page.getByRole('group', { name: 'Conversation general' })).toBeVisible()
  await expect(page.getByRole('group', { name: 'Conversation Bob' })).toHaveCount(0)
})


for (const [service, roomId] of [['Teams', '!general:test'], ['WhatsApp', '!bob:test']]) {
  test(`${service} messages use icon-only delivery status and open read receipts`, async ({ page }) => {
    const timestamp = Date.now()
    const ownMessage = { ...base, sender: 'Alice', own: true, timestamp }
    await mount(page, roomId, service, undefined, [
      { ...ownMessage, id: '$unconfirmed', body: 'Awaiting bridge confirmation' },
      { ...ownMessage, id: '$sent', body: 'Confirmed by bridge', bridgeStatus: 'sent' },
      { ...ownMessage, id: '$delivered', body: 'Delivered to recipient', bridgeStatus: 'delivered' },
      { ...ownMessage, id: '$read', body: 'Opened by recipient', readBy: [{ userId: '@carol:test', name: 'Carol', timestamp, exact: true }] },
    ])

    const messages = page.getByRole('log', { name: 'Messages' }).getByRole('article')
    for (const body of ['Awaiting bridge confirmation', 'Confirmed by bridge']) {
      const sent = messages.filter({ hasText: body }).getByRole('img', { name: 'Sent', exact: true })
      await expect(sent).toHaveAttribute('data-send-state', 'sent')
      await expect(sent).toHaveClass(/text-gray-400/)
      await expect(sent.locator('svg.lucide-check')).toBeVisible()
      await expect(sent).toHaveText('')
    }
    const delivered = messages.filter({ hasText: 'Delivered to recipient' }).getByRole('img', { name: 'Delivered', exact: true })
    await expect(delivered).toHaveAttribute('data-send-state', 'received')
    await expect(delivered).toHaveClass(/text-gray-400/)
    await expect(delivered.locator('svg.lucide-check-check')).toBeVisible()
    await expect(delivered).toHaveText('')
    const read = messages.filter({ hasText: 'Opened by recipient' }).getByRole('button', { name: 'Read; show receipts' })
    const readIndicator = read.locator('[data-send-state="read"]')
    await expect(readIndicator).toHaveClass(/text-blue-500/)
    await expect(readIndicator.locator('svg.lucide-check-check')).toBeVisible()
    await expect(read).toHaveText('')
    await read.click()
    await expect(page.getByText('Read receipts', { exact: true })).toBeVisible()
    await expect(page.getByRole('dialog').getByText('Carol', { exact: true })).toBeVisible()
  })
}

test.describe('mobile Messenger delivery alignment', () => {
  test.use({ viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true })

  test('sent and read Teams messages share the same right edge', async ({ page }) => {
    const timestamp = Date.now()
    const ownMessage = { ...base, sender: 'Alice', own: true, timestamp }
    await mount(page, '!bob:test', 'Teams', undefined, [
      { ...ownMessage, id: '$sent-mobile', body: 'I’ll take a look tomorrow.', bridgeStatus: 'sent' },
      { ...ownMessage, id: '$read-mobile', body: 'Thanks for sending that over!', readBy: [{ userId: '@bob:test', name: 'Bob', timestamp, exact: true }] },
    ])

    const sent = page.locator('[data-message-id="$sent-mobile"] [data-messenger-bubble]')
    const read = page.locator('[data-message-id="$read-mobile"] [data-messenger-bubble]')
    await expect(sent).toBeVisible()
    await expect(read).toBeVisible()
    const sentRight = await sent.evaluate(element => element.getBoundingClientRect().right)
    const readRight = await read.evaluate(element => element.getBoundingClientRect().right)
    expect(readRight).toBeCloseTo(sentRight, 1)
    await page.getByRole('button', { name: 'Read; show receipts' }).tap()
    await expect(page.getByRole('dialog')).toContainText('Read receipts')
  })
})

test('loading earlier Teams messages keeps the conversation viewport stable', async ({ page }) => {
  let finishLoading!: () => void
  const earlier = new Promise<void>(resolve => { finishLoading = resolve })
  // An underfilled transcript backfills on open. Start with enough content to
  // exercise pagination after the reader scrolls up in an open conversation.
  await page.setViewportSize({ width: 1080, height: 600 })
  const recent = 'Release check completed.'
  await mount(page, '!general:test', 'Teams', earlier, Array.from({ length: 22 }, (_, index) => ({
    ...base, id: '$recent' + index, sender: 'Carol', body: `${recent} ${index}`, timestamp: Date.now() + index,
  })))
  const viewport = page.locator('[data-conversation-viewport]')
  const log = page.getByRole('log', { name: 'Messages' })
  await expect(log.getByText(`${recent} 21`, { exact: true })).toBeVisible()
  const before = await viewport.boundingBox()
  await log.hover()
  await page.mouse.wheel(0, -3000)
  await expect.poll(() => log.evaluate(el => el.scrollTop)).toBe(0)
  await expect(page.getByRole('status').filter({ hasText: 'Loading earlier messages' })).toBeVisible()
  const message = log.getByText('Deploy done', { exact: true })
  await expect(message).toBeVisible()
  const messageBefore = await message.boundingBox()
  expect(await viewport.boundingBox()).toEqual(before)
  finishLoading()
  await expect(page.getByRole('status').filter({ hasText: 'Loading earlier messages' })).toHaveCount(0)
  expect(await viewport.boundingBox()).toEqual(before)
  expect(await message.boundingBox()).toEqual(messageBefore)
})

test('Unread reveals counted conversations across services and collapsed teams', async ({ page }) => {
  await mount(page)
  const team = page.getByRole('button', { name: 'Team Engineering' })
  const channel = page.getByRole('group', { name: 'Conversation general' })
  const filters = page.getByRole('group', { name: 'Filter conversations' })
  await team.click()
  await expect(channel).toHaveCount(0)
  await filters.getByRole('button', { name: 'WhatsApp', exact: true }).click()
  const search = page.getByRole('textbox', { name: 'Search conversations and messages' })
  await search.fill('Bob')

  const unread = filters.getByRole('button', { name: /^Unread/ })
  await expect(unread).toHaveText('Unread 2')
  await unread.click()
  await expect(search).toHaveValue('')
  await expect(channel).toBeVisible()
  await expect(page.getByRole('group', { name: 'Conversation random' })).toHaveCount(0)
  await expect(page.getByRole('group', { name: 'Conversation Bob' })).toHaveCount(0)
})

test('Teams channel groups thread replies under their post and keeps replies with unloaded roots visible', async ({ page }) => {
  const reply = { ...base, sender: 'Bob', own: false, timestamp: Date.now() }
  await mount(page, '!general:test', 'Teams', undefined, [
    { ...reply, id: '$thread', body: 'Native thread reply', threadRootId: '$g1' },
    { ...reply, id: '$bridged', body: 'Bridged channel reply', replyTo: { id: '$thread', sender: 'Bob', body: 'Native thread reply' } },
    { ...reply, id: '$unloaded', body: 'Reply with older root', threadRootId: '$older' },
  ])
  const thread = page.getByRole('region', { name: 'Thread replies' })
  await expect(thread).toHaveCount(1)
  await expect(thread.locator('..')).toContainText('Deploy done')
  await expect(thread.locator('[data-message-id]')).toHaveCount(2)
  await expect(thread.locator('[data-message-id="$bridged"]')).toContainText('Bridged channel reply')
  await expect(page.locator('[data-message-id="$unloaded"]')).toBeVisible()
})

test('a staged Messenger image can be inspected without sending or removing it', async ({ page }) => {
  const calls = await mount(page)
  const composer = page.locator('[data-conversation-composer]')
  await composer.locator('input[type="file"]').setInputFiles({
    name: 'preview.png', mimeType: 'image/png',
    buffer: Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=', 'base64'),
  })
  const trigger = composer.getByRole('button', { name: 'Expand image preview.png' })
  await trigger.click()
  await expect(page.getByRole('dialog', { name: 'preview.png' })).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(trigger).toBeFocused()
  await composer.getByRole('button', { name: 'Remove preview.png' }).click()
  await expect(trigger).toHaveCount(0)
  expect(calls.some(call => call.action === 'attachment')).toBe(false)
})

test('Messenger pastes an image inside the draft at the caret and sends it as an attachment', async ({ page }) => {
  const calls = await mount(page)
  const editor = page.locator('[data-conversation-composer] [contenteditable="true"]')
  await editor.fill('Before after')
  await editor.evaluate(el => {
    const range = document.createRange()
    range.setStart(el.firstChild!, 7)
    range.collapse(true)
    window.getSelection()!.removeAllRanges()
    window.getSelection()!.addRange(range)
    const clipboardData = new DataTransfer()
    const png = atob('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+aZksAAAAASUVORK5CYII=')
    clipboardData.items.add(new File([Uint8Array.from(png, byte => byte.charCodeAt(0))], 'paste.png', { type: 'image/png' }))
    el.dispatchEvent(new ClipboardEvent('paste', { clipboardData, bubbles: true, cancelable: true }))
  })
  const image = editor.locator('[data-segment-type="image"]')
  await expect(image).toBeVisible()
  expect(await image.evaluate(el => [el.previousSibling?.textContent, el.nextSibling?.textContent])).toEqual(['Before ', 'after'])
  await page.getByRole('button', { name: 'Send message', exact: true }).click()
  await expect(image).toHaveCount(0)
  await expect.poll(() => calls.find(call => call.action === 'attachment')).toMatchObject({
    name: 'paste.png', mime: 'image/png', caption: 'Before after',
  })
})

function samplePdf() {
  const firstPage = [
    '0.12 0.26 0.42 rg 28 152 304 2 re f',
    'BT /F1 22 Tf 28 122 Td (Quarterly project update) Tj',
    '/F1 12 Tf 0 -25 Td (Planning review - December 2026) Tj',
    '0 -20 Td (3 milestones complete. Next: pilot rollout.) Tj ET',
  ].join('\n')
  const secondPage = 'BT /F1 22 Tf 28 122 Td (Next quarter milestones) Tj ET'
  const stream = (content: string) => `<< /Length ${content.length} >>\nstream\n${content}\nendstream`
  const objects = [
    '<< /Type /Catalog /Pages 2 0 R >>',
    '<< /Type /Pages /Kids [3 0 R 6 0 R] /Count 2 >>',
    '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 360 180] /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>',
    stream(firstPage),
    '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>',
    '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 360 180] /Resources << /Font << /F1 5 0 R >> >> /Contents 7 0 R >>',
    stream(secondPage),
  ]
  let pdf = '%PDF-1.4\n'
  const offsets = objects.map((object, index) => {
    const offset = pdf.length
    pdf += `${index + 1} 0 obj\n${object}\nendobj\n`
    return String(offset).padStart(10, '0') + ' 00000 n \n'
  })
  return Buffer.from(pdf + `xref\n0 ${objects.length + 1}\n0000000000 65535 f \n${offsets.join('')}trailer\n<< /Size ${objects.length + 1} /Root 1 0 R >>\nstartxref\n${pdf.length}\n%%EOF`)
}

for (const width of [1280, 390, 320]) {
  test(`Teams mentions and attachment cards at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 900 })
    const message = { ...base, sender: 'Jordan Lee', senderId: '@jordan:test', own: false, timestamp: Date.now() }
    const media = new Map([
      ['mxc://test/pdf', samplePdf()],
      ['mxc://test/csv', Buffer.from('Owner,Status\nCarol,Ready\n')],
      ['mxc://test/zip', Buffer.from('example archive')],
    ])
    const calls = await mount(page, '!general:test', 'Teams', undefined, [
      { ...message, id: '$mention', body: 'Thanks @Carol Chen. Here are the files for the planning review.',
        formattedBody: '<p>Thanks <a href="https://matrix.to/#/@carol:test">@Carol Chen</a>. Here are the files for the planning review.</p>' },
      { ...message, id: '$pdf', body: 'Quarterly project update.pdf', attachment: { url: 'mxc://test/pdf', name: 'Quarterly project update.pdf', mime: 'application/pdf', image: false, size: media.get('mxc://test/pdf')!.length } },
      { ...message, id: '$csv', body: 'Planning tracker.csv', attachment: { url: 'mxc://test/csv', name: 'Planning tracker.csv', mime: 'text/csv', image: false, size: 25 } },
      { ...message, id: '$zip', body: 'Supporting files.zip', attachment: { url: 'mxc://test/zip', name: 'Supporting files.zip', mime: 'application/zip', image: false, size: 15 } },
    ], media)
    if (width === 390) await page.evaluate(() => document.documentElement.classList.add('dark'))
    const mention = page.getByRole('link', { name: '@Carol Chen' })
    await expect(mention).toHaveAttribute('data-messenger-mention', 'true')
    const preview = page.getByRole('button', { name: 'Preview Quarterly project update.pdf' })
    const thumbnail = page.getByRole('button', { name: 'Open Quarterly project update.pdf' })
    const firstPage = thumbnail.locator('img')
    await expect(firstPage).toBeVisible({ timeout: 15_000 })
    expect(await firstPage.evaluate(async (image: HTMLImageElement) => {
      await image.decode()
      const canvas = document.createElement('canvas')
      canvas.width = image.naturalWidth
      canvas.height = image.naturalHeight
      canvas.getContext('2d')!.drawImage(image, 0, 0)
      const pixels = canvas.getContext('2d')!.getImageData(0, 0, canvas.width, canvas.height).data
      return pixels.some((channel, index) => index % 4 === 3 && channel === 255 && pixels[index - 1] < 128)
    })).toBe(true)
    if (width === 1280) {
      mkdirSync(path.resolve(__dirname, '../../.jait/shots'), { recursive: true })
      await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/messenger-pdf-first-page.png') })
    }
    await expect(preview).toBeVisible()
    await thumbnail.click()
    const dialog = page.getByRole('dialog', { name: 'Quarterly project update.pdf' })
    await expect(dialog.locator('[data-page="1"] canvas')).toBeVisible()
    await expect(dialog.getByText('2 pages', { exact: true })).toBeVisible()
    if (width === 1280) await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/messenger-pdf-document.png') })
    const secondPage = dialog.locator('[data-page="2"]')
    await secondPage.scrollIntoViewIfNeeded()
    await expect(secondPage.locator('.project-pdf-text-layer')).toContainText('Next quarter milestones')
    await page.keyboard.press('Escape')
    await page.getByRole('button', { name: 'Preview Planning tracker.csv' }).click()
    await expect(page.getByRole('dialog')).toContainText('Carol,Ready')
    await page.keyboard.press('Escape')
    await expect(page.getByRole('button', { name: 'Preview Supporting files.zip' })).toHaveCount(0)
    const download = page.waitForEvent('download')
    await page.getByRole('button', { name: 'Download Supporting files.zip' }).click()
    expect((await download).suggestedFilename()).toBe('Supporting files.zip')
    const editor = page.locator('[data-conversation-composer] [contenteditable="true"]')
    await editor.fill('Can you check this, @car')
    await expect(page.getByRole('button', { name: '@Carol Chen' })).toBeVisible()
    if (width === 1280) await editor.press('Enter')
    else await page.getByRole('button', { name: '@Carol Chen' }).click()
    await expect(editor).toContainText('@Carol Chen')
    if (width === 1280) await editor.press('Enter')
    else await page.getByRole('button', { name: 'Send message', exact: true }).click()
    await expect.poll(() => calls.find(call => call.action === 'send')).toMatchObject({
      text: 'Can you check this, @Carol Chen',
      mentionParts: [{ text: 'Can you check this, ' }, { text: '@Carol Chen', userId: '@carol:test' }],
    })
    await expect(page.getByRole('link', { name: '@Carol Chen' })).toHaveCount(2)
  })
}

test('Messenger lazily loads PDFs and reuses the rendered first page', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 })
  await page.addInitScript(() => {
    const toBlob = HTMLCanvasElement.prototype.toBlob
    HTMLCanvasElement.prototype.toBlob = function (this: HTMLCanvasElement, ...args) {
      const counts = document.documentElement.dataset
      counts.encodedPreviews = String(Number(counts.encodedPreviews ?? 0) + 1)
      return toBlob.apply(this, args)
    }
  })
  const message = { ...base, sender: 'Jordan Lee', senderId: '@jordan:test', own: false }
  const timestamp = Date.now()
  const pdf = (id: string, url: string, name: string, index: number) => ({
    ...message, id, body: name, timestamp: timestamp + index,
    attachment: { url, name, mime: 'application/pdf', image: false },
  })
  const olderUrl = 'mxc://test/older-pdf'
  const latestUrl = 'mxc://test/latest-pdf'
  const requested: string[] = []
  page.on('request', request => {
    if (new URL(request.url()).pathname === '/api/messenger/media') requested.push(request.postDataJSON().url)
  })
  await mount(page, '!general:test', 'Teams', undefined, [
    pdf('$older-pdf', olderUrl, 'Older.pdf', 0),
    ...Array.from({ length: 28 }, (_, index) => ({
      ...message, id: `$filler-${index}`, body: `Chat message ${index}`, timestamp: timestamp + index + 1,
    })),
    pdf('$latest-pdf', latestUrl, 'Latest.pdf', 29),
    pdf('$duplicate-pdf', latestUrl, 'Shared again.pdf', 30),
  ], new Map([[olderUrl, samplePdf()], [latestUrl, samplePdf()]]))
  const latest = page.getByRole('button', { name: 'Open Latest.pdf' })
  const duplicate = page.getByRole('button', { name: 'Open Shared again.pdf' })
  const older = page.getByRole('button', { name: 'Open Older.pdf' })
  await latest.scrollIntoViewIfNeeded()
  await expect(latest.locator('img')).toBeVisible({ timeout: 15_000 })
  await duplicate.scrollIntoViewIfNeeded()
  await expect(duplicate.locator('img')).toBeVisible()
  await expect(older).not.toBeInViewport()
  expect(requested.filter(url => url === latestUrl)).toHaveLength(1)
  expect(requested).not.toContain(olderUrl)
  await expect(page.locator('html')).toHaveAttribute('data-encoded-previews', '1')
  const log = page.getByRole('log', { name: 'Messages' })
  await log.hover()
  await page.mouse.wheel(0, -4000)
  await expect(older.locator('img')).toBeVisible({ timeout: 15_000 })
  await expect(page.locator('html')).toHaveAttribute('data-encoded-previews', '2')
  await expect(latest).toHaveCount(0)
  await page.mouse.wheel(0, 4000)
  await expect(latest.locator('img')).toBeVisible()
  await expect(page.locator('html')).toHaveAttribute('data-encoded-previews', '2')
})

test('desktop Messenger zooms a single image and album photos with the wheel', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 })
  const timestamp = Date.now()
  const sender = { ...base, sender: 'Bob', own: false }
  const icon = readFileSync(path.resolve(__dirname, '../../apps/web/public/apple-touch-icon.png'))
  const photo = (id: string, offset: number, name: string) => ({
    ...sender, id: `$${id}`, timestamp: timestamp + offset, body: name,
    attachment: { url: `mxc://test/${id}`, name, mime: 'image/png', image: true },
  })
  const photos = [photo('icon', 0, 'Jait app icon.png'), photo('first', 2, 'Album first.png'), photo('second', 3, 'Album second.png')]
  await mount(page, '!bob:test', 'Slack', undefined, [
    photos[0], { ...sender, id: '$text', body: 'Here are the album copies.', timestamp: timestamp + 1 }, ...photos.slice(1),
  ], new Map(photos.map(message => [message.attachment.url, icon])))

  await page.getByRole('button', { name: 'Open image Jait app icon.png' }).click()
  const dialog = page.getByRole('dialog')
  const image = dialog.getByRole('img', { name: 'Jait app icon.png' })
  const viewport = dialog.getByRole('region', { name: 'Image viewport' })
  await expect(image).toBeVisible()
  await viewport.hover()
  const width = (await image.boundingBox())!.width
  await page.mouse.wheel(0, -240)
  await expect.poll(async () => (await image.boundingBox())!.width, { timeout: 3000 }).toBeGreaterThan(width)
  await expect(dialog.getByRole('status', { name: 'Image zoom' })).not.toHaveText('100%')
  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/messenger-image-wheel-zoom.png') })
  await page.mouse.wheel(0, 240)
  await expect.poll(async () => (await image.boundingBox())!.width).toBeCloseTo(width)
  await dialog.getByRole('button', { name: 'Zoom in' }).focus()
  await page.keyboard.press('Enter')
  await expect.poll(async () => (await image.boundingBox())!.width).toBeGreaterThan(width)
  await viewport.hover()
  await page.mouse.wheel(0, -300)
  await page.mouse.wheel(0, -300)
  await expect.poll(async () => (await image.boundingBox())!.height).toBeGreaterThan((await viewport.boundingBox())!.height)
  const imageTop = (await image.boundingBox())!.y
  const area = (await viewport.boundingBox())!
  await page.mouse.down()
  await page.mouse.move(area.x + area.width / 2, area.y + area.height / 2 + 40, { steps: 4 })
  await page.mouse.up()
  await expect.poll(async () => (await image.boundingBox())!.y).toBeGreaterThan(imageTop)
  await dialog.getByRole('button', { name: 'Reset zoom' }).click()
  await expect.poll(async () => (await image.boundingBox())!.width).toBeCloseTo(width)
  await page.keyboard.press('Escape')

  await page.getByRole('button', { name: 'Open image Album first.png' }).click()
  await expect(dialog.getByRole('img', { name: 'Album first.png' })).toBeVisible()
  await viewport.hover()
  await page.mouse.wheel(0, -240)
  await expect(dialog.getByRole('status', { name: 'Image zoom' })).not.toHaveText('100%')
  await dialog.getByRole('button', { name: 'Next image' }).click()
  await expect(dialog.getByRole('img', { name: 'Album second.png' })).toBeVisible()
  await expect(dialog.getByRole('status', { name: 'Image zoom' })).toHaveText('100%')
})
