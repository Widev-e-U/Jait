import { expect, test } from '@playwright/test'
import { resolve } from 'node:path'
import type { MessengerMessage } from '../../apps/web/src/lib/messenger/model'

const shotsDir = resolve(__dirname, '../../.jait/shots')

test.use({ screenshot: 'off' })

test('Messenger catches up on tab return and animates live messages and reactions', async ({ page }) => {
  const roomId = '!room:test'
  const timestamp = Date.now() - 60_000
  const message = (id: string, body: string, time: number, own = false): MessengerMessage => ({
    id, body, timestamp: time, sender: own ? 'Alice' : 'Bob', own,
    encrypted: false, unableToDecrypt: false, pending: false, failed: false,
  })
  const reaction = { key: '👍', count: 1, senders: ['Bob'], own: false }
  const existing = { ...message('$history', 'Existing message', timestamp), reactions: [reaction] }
  const messages = [
    ...Array.from({ length: 28 }, (_, index) => message('$older' + index, `Prior message ${index}`, timestamp - (28 - index) * 60_000)),
    existing,
  ]
  let typing: string[] = []
  await page.route('**/api/messenger**', async route => {
    const url = new URL(route.request().url())
    if (url.pathname.endsWith('/command')) {
      const command = route.request().postDataJSON()
      if (command.action === 'send') {
        messages.push(message('$outgoing', command.text, Date.now(), true))
        return route.fulfill({ json: { eventId: '$outgoing' } })
      }
      // Catch-up must work independently of the read command and its follow-up GET.
      if (command.action === 'read') return route.fulfill({ status: 502, json: {} })
      if (command.action === 'react') {
        existing.reactions = [{ ...reaction, count: 2, senders: ['Bob', 'Alice'], own: true }]
      }
      return route.fulfill({ json: { ok: true } })
    }
    return route.fulfill({ json: { snapshot: {
      status: 'ready', error: null, notifications: false, assistantAccess: false,
      session: { homeserver: 'https://matrix.test', userId: '@alice:test', deviceId: 'A' },
      rooms: [{ id: roomId, name: 'Bob', membership: 'join', unread: 0, service: 'WhatsApp', network: '', timestamp, preview: 'Existing message' }],
      selectedRoomId: url.searchParams.get('roomId'), messages: url.searchParams.has('roomId') ? messages : [], typing,
    } } })
  })
  await page.addInitScript(() => {
    Object.defineProperty(document, 'visibilityState', {
      get: () => document.documentElement.dataset.visibility ?? 'visible',
    })
    document.hasFocus = () => document.visibilityState === 'visible'
    const animate = Element.prototype.animate
    Element.prototype.animate = function (...args) {
      if (this.hasAttribute('data-message-id')) {
        const record = document.documentElement.dataset
        record.messageAnimations = [...(record.messageAnimations?.split(',') ?? []), this.textContent].join(',')
      }
      if (this.parentElement?.hasAttribute('data-conv-key')) {
        const record = document.documentElement.dataset
        record.pushAnimation = [record.pushAnimation, this.textContent].filter(Boolean).join(',')
      }
      if (this.hasAttribute('data-messenger-reaction-key')) {
        document.documentElement.dataset.reactionAnimation = this.getAttribute('data-messenger-reaction-key') ?? ''
      }
      return animate.apply(this, args)
    }
  })
  await page.goto('/src/e2e-fixtures/messenger-gateway.html?roomId=%21room%3Atest')
  const log = page.getByRole('log', { name: 'Messages' })
  const animations = () => page.locator('html').getAttribute('data-message-animations')
  const notifyChanged = () => page.evaluate(async () => {
    const { publishGatewayEvent } = await import('/src/lib/gateway-events.ts')
    publishGatewayEvent('messenger.changed')
  })
  await expect(log.getByText('Existing message')).toBeVisible()
  const historyBottom = await log.evaluate(element => {
    const row = element.querySelector('[data-message-id="$history"]')!
    return element.getBoundingClientRect().bottom - row.getBoundingClientRect().bottom
  })
  expect(historyBottom).toBeLessThan(60)
  expect(await animations()).toBeNull()
  await expect(page.locator('html')).not.toHaveAttribute('data-reaction-animation')

  const logHeight = await log.evaluate(element => element.clientHeight)
  typing = ['Bob']
  await notifyChanged()
  await expect(page.getByRole('status').filter({ hasText: 'Bob is typing' })).toBeVisible()
  expect(await log.evaluate(element => element.clientHeight)).toBe(logHeight)
  typing = []

  const setVisibility = (visibility: 'visible' | 'hidden') => page.evaluate(state => {
    document.documentElement.dataset.visibility = state
    document.dispatchEvent(new Event('visibilitychange'))
    window.dispatchEvent(new Event(state === 'visible' ? 'focus' : 'blur'))
  }, visibility)
  await setVisibility('hidden')
  messages.push(message('$incoming', 'New since you switched tabs', Date.now()))
  const inboxRefresh = page.waitForResponse(response => {
    const url = new URL(response.url())
    return url.pathname === '/api/messenger' && !url.searchParams.has('roomId')
  })
  await notifyChanged()
  await inboxRefresh
  await expect(log.getByText('Existing message')).toBeVisible()
  await expect(log.getByText('New since you switched tabs')).toHaveCount(0)
  await setVisibility('visible')
  await expect(log.getByText('New since you switched tabs')).toBeVisible()
  await expect.poll(animations).toContain('New since you switched tabs')
  await expect(page.locator('html')).toHaveAttribute('data-push-animation', /Existing message/)

  await log.getByRole('button', { name: '👍 reaction by Bob' }).click()
  await expect(log.getByRole('button', { name: '👍 reactions by Bob, Alice' })).toHaveAttribute('aria-pressed', 'true')
  await expect(page.locator('html')).toHaveAttribute('data-reaction-animation', '👍')
  const reactionBelowBubble = await log.locator('[data-message-id="$history"]').evaluate(element => {
    const bubble = element.querySelector('[data-messenger-bubble]')!.getBoundingClientRect()
    const pill = element.querySelector('[data-reaction-pills]')!.getBoundingClientRect()
    return pill.top > (bubble.top + bubble.bottom) / 2
  })
  expect(reactionBelowBubble).toBe(true)
  if (test.info().project.name === 'mobile-chrome') {
    await page.screenshot({ path: resolve(shotsDir, 'messenger-tab-catch-up-and-reaction-final.png'), animations: 'disabled' })
  }

  const editor = page.getByRole('textbox', { name: 'Message', exact: true })
  await editor.fill('Live outgoing message')
  await page.getByRole('button', { name: 'Send message', exact: true }).click()
  await expect(log.locator('[data-message-id="$outgoing"]')).toBeVisible()
  await expect.poll(async () => (await animations())?.match(/Live outgoing message/g)?.length).toBe(1)

  await page.emulateMedia({ reducedMotion: 'reduce' })
  await page.locator('html').evaluate(element => {
    element.removeAttribute('data-reaction-animation')
    element.removeAttribute('data-push-animation')
  })
  existing.reactions.push({ key: '❤️', count: 1, senders: ['Bob'], own: false })
  messages.push(message('$reduced', 'Reduced motion message', Date.now()))
  await notifyChanged()
  await expect(log.getByText('Reduced motion message')).toBeVisible()
  expect(await animations()).not.toContain('Reduced motion message')
  await expect(log.getByRole('button', { name: '❤️ reaction by Bob' })).toBeVisible()
  await expect(page.locator('html')).not.toHaveAttribute('data-reaction-animation')
  await expect(page.locator('html')).not.toHaveAttribute('data-push-animation')

  await page.emulateMedia({ reducedMotion: 'no-preference' })
  await log.evaluate(element => {
    element.dispatchEvent(new WheelEvent('wheel', { deltaY: -element.scrollHeight }))
    element.scrollTop = 0
  })
  const oldest = log.getByText('Prior message 0', { exact: true })
  await expect(oldest).toBeInViewport()
  await expect(page.getByRole('button', { name: 'Scroll to latest message' })).toBeVisible()
  messages.push(message('$detached', 'New while reading history', Date.now()))
  const roomRefresh = page.waitForResponse(response => new URL(response.url()).searchParams.get('roomId') === roomId)
  await notifyChanged()
  await roomRefresh
  await expect(oldest).toBeInViewport()
  await expect(page.locator('html')).not.toHaveAttribute('data-push-animation')
  await page.getByRole('button', { name: 'Scroll to latest message' }).click()
  await expect(log.getByText('New while reading history')).toBeInViewport()
})

test('Messenger keeps held-key edits local and restores drafts', async ({ page }) => {
  const roomId = '!room:test'
  const rooms = [{ id: roomId, name: 'Bob' }, { id: '!other:test', name: 'Riley' }].map(room => ({
    ...room, membership: 'join', unread: 0, service: 'WhatsApp', network: '', timestamp: Date.now(), preview: '',
  }))
  const sends: string[] = []
  await page.route('**/api/messenger**', route => {
    const url = new URL(route.request().url())
    if (url.pathname.endsWith('/command')) {
      const command = route.request().postDataJSON()
      if (command.action === 'send') {
        sends.push(command.text)
        return route.fulfill({ status: 502, json: { error: 'Test send failed' } })
      }
      return route.fulfill({ json: { ok: true } })
    }
    return route.fulfill({ json: { snapshot: {
      status: 'ready', error: null, notifications: false, assistantAccess: false,
      session: { homeserver: 'https://matrix.test', userId: '@alice:test', deviceId: 'A' },
      rooms, selectedRoomId: url.searchParams.get('roomId'), messages: [], typing: [],
    } } })
  })
  await page.goto('/src/e2e-fixtures/messenger-gateway.html?roomId=%21room%3Atest')
  const composer = page.getByRole('textbox', { name: 'Message', exact: true })
  await expect(composer).toBeEditable()
  await composer.fill('Draft message')
  await composer.press('End')
  await composer.evaluate(editor => {
    const descriptor = Object.getOwnPropertyDescriptor(Node.prototype, 'textContent')!
    let reads = 0
    Object.defineProperty(Node.prototype, 'textContent', {
      ...descriptor,
      get(this: Node) {
        if (this.parentNode === editor && this.nodeType === Node.TEXT_NODE) reads++
        return descriptor.get!.call(this)
      },
    })
    editor.addEventListener('keyup', () => {
      Object.defineProperty(Node.prototype, 'textContent', descriptor)
      editor.setAttribute('data-test-text-reads', String(reads))
    }, { once: true })
  })

  const repeats = 30
  for (let index = 0; index < repeats; index++) await page.keyboard.down('a')
  await page.keyboard.up('a')
  const draft = `Draft message${'a'.repeat(repeats)}`
  await expect(composer).toHaveText(draft)
  // Each key needs at most one read for plain text and one for the ordered segments.
  const reads = Number(await composer.getAttribute('data-test-text-reads'))
  expect(reads).toBeGreaterThan(0)
  expect(reads).toBeLessThanOrEqual(repeats * 2)
  await expect(composer).toBeFocused()
  expect(sends).toEqual([])
  if (test.info().project.name === 'chromium') {
    await page.screenshot({ path: resolve(shotsDir, 'messenger-composer-key-repeat.png') })
  }

  const back = page.getByRole('button', { name: 'Back to conversations' })
  if (await back.isVisible()) await back.click()
  await page.getByRole('group', { name: 'Conversation Riley' }).getByRole('button', { name: 'Riley WhatsApp' }).click()
  await expect(composer).toBeEmpty()
  if (await back.isVisible()) await back.click()
  await page.getByRole('group', { name: 'Conversation Bob' }).getByRole('button', { name: 'Bob WhatsApp' }).click()
  await expect(composer).toHaveText(draft)
  await page.getByRole('button', { name: 'Send message', exact: true }).click()
  await expect.poll(() => sends).toEqual([draft])
  await expect(composer).toHaveText(draft)
})

test('Messenger groups consecutive messages and keeps their actions accessible', async ({ page, hasTouch }) => {
  const roomId = '!room:test'
  const timestamp = new Date(2026, 10, 27, 10, 30).getTime()
  const message = (id: string, body: string, offset: number, sender = 'Riley') => ({
    id, body, sender, timestamp: timestamp + offset, own: sender === 'Alice',
    encrypted: false, unableToDecrypt: false, pending: false, failed: false,
  })
  const messages = [
    message('$first', 'I found the deployment notes.', 0),
    message('$second', 'The dates are in the release history.', 20_000),
    message('$third', 'I can add those to the document.', 40_000),
    message('$own-first', 'That would be great, thanks!', 65_000, 'Alice'),
    message('$own-second', 'Please include the staging dates too.', 65_000 + 16 * 60_000, 'Alice'),
    message('$later', 'The document is updated.', 1_420_000),
  ]
  await page.route('**/api/messenger**', route => route.fulfill({ json: { snapshot: {
    status: 'ready', error: null, notifications: false, assistantAccess: false,
    session: { homeserver: 'https://matrix.test', userId: '@alice:test', deviceId: 'A' },
    rooms: [{ id: roomId, name: 'Riley', membership: 'join', unread: 0, service: 'WhatsApp', network: '', timestamp, preview: messages.at(-1)?.body }],
    selectedRoomId: roomId, messages, typing: [],
  } } }))
  if (hasTouch) {
    await page.addInitScript(() => {
      Object.defineProperty(navigator, 'vibrate', { value: (duration: number) => {
        const data = document.documentElement.dataset
        data.vibrations = data.vibrations ? `${data.vibrations},${duration}` : String(duration)
        return true
      } })
    })
  }
  await page.setViewportSize({ width: hasTouch ? 390 : 1100, height: 705 })
  await page.goto('/src/e2e-fixtures/messenger-gateway.html?roomId=%21room%3Atest')
  const log = page.getByRole('log', { name: 'Messages' })
  const row = (id: string) => log.locator(`[data-message-id="${id}"]`)
  await expect(row('$later')).toBeVisible()
  await expect(log.locator('time')).toHaveCount(3)
  await expect(log.getByText('Riley', { exact: true })).toHaveCount(2)
  await expect(log.locator('[data-day-divider]')).toHaveCount(1)
  await expect(row('$own-second').locator('time')).toHaveCount(0)
  await expect(row('$own-first').getByRole('img', { name: 'Sent', exact: true })).toHaveCount(0)
  await expect(row('$own-second').getByRole('img', { name: 'Sent', exact: true })).toBeVisible()
  const firstBubble = row('$own-first').locator('[data-messenger-bubble]')
  const secondBubble = row('$own-second').locator('[data-messenger-bubble]')
  await expect.poll(async () => {
    const [first, second] = await Promise.all([firstBubble.boundingBox(), secondBubble.boundingBox()])
    return first && second ? Math.abs(first.x + first.width - second.x - second.width) : Infinity
  }).toBeLessThan(1)
  const messageOptions = (id: string) => row(id).getByRole('button', { name: 'Message options' })
  const followUp = row('$second').getByText(messages[1].body, { exact: true })
  const options = messageOptions('$second')
  await expect(messageOptions('$first')).toHaveCSS('clip', hasTouch ? 'rect(0px, 0px, 0px, 0px)' : 'auto')
  const ownOptions = messageOptions('$own-first')
  await expect(options).toHaveCSS('opacity', '0')
  await expect(ownOptions).toHaveCSS('opacity', '0')
  await expect(messageOptions('$own-second')).toHaveCSS('opacity', '0')
  await page.screenshot({ path: resolve(shotsDir, hasTouch ? 'messenger-grouped-messages-touch.png' : 'messenger-grouped-messages.png') })
  if (hasTouch) {
    await expect(options).toHaveCSS('pointer-events', 'none')
    const bounds = (await followUp.boundingBox())!
    const touch = { pointerType: 'touch', isPrimary: true, clientX: bounds.x + 8, clientY: bounds.y + 8 }
    await followUp.dispatchEvent('pointerdown', touch)
    await followUp.dispatchEvent('contextmenu', touch)
    await expect(page.getByRole('button', { name: 'Forward', exact: true })).toBeVisible()
    await followUp.dispatchEvent('contextmenu', touch)
    await expect(page.locator('html')).toHaveAttribute('data-vibrations', '10')
    await followUp.dispatchEvent('pointerup', touch)
    await page.screenshot({ path: resolve(shotsDir, 'messenger-touch-hold-menu.png') })
    await page.keyboard.press('Escape')
    await expect(page.getByRole('toolbar', { name: 'Message reactions' })).toHaveCount(0)

    const swipeEnd = { ...touch, clientX: touch.clientX + 80 }
    await followUp.dispatchEvent('pointerdown', touch)
    await followUp.dispatchEvent('pointermove', swipeEnd)
    await followUp.dispatchEvent('pointerup', swipeEnd)
    await expect(page.locator('[data-reply-preview]')).toContainText(messages[1].body)
    await expect(page.locator('html')).toHaveAttribute('data-vibrations', '10,10')
    await page.getByRole('button', { name: 'Cancel reply' }).click()
  } else {
    await row('$own-first').getByText(messages[3].body, { exact: true }).hover()
    await expect(ownOptions).toHaveCSS('opacity', '1')
    await expect(messageOptions('$own-second')).toHaveCSS('opacity', '0')
    await page.screenshot({ path: resolve(shotsDir, 'messenger-grouped-messages-hover.png') })
    await followUp.hover()
    await expect(ownOptions).toHaveCSS('opacity', '0')
    await expect(options).toHaveCSS('opacity', '1')
    await page.mouse.move(0, 0)
    await expect(options).toHaveCSS('opacity', '0')
  }
  await options.focus()
  await page.keyboard.press('Enter')
  await expect(page.getByRole('menuitem', { name: 'Forward' })).toBeVisible()
  await page.keyboard.press('Escape')
})

test('Messenger switches message, reaction and picker emoji artwork with the conversation service', async ({ page }) => {
  test.slow() // Open and search the full emoji grid for each of four services.
  const rooms = [
    { id: '!teams:test', name: 'Design', service: 'Teams' },
    { id: '!whatsapp:test', name: 'Weekend', service: 'WhatsApp' },
    { id: '!discord:test', name: 'Game night', service: 'Discord' },
    { id: '!telegram:test', name: 'Travel', service: 'Telegram' },
  ].map(room => ({ ...room, membership: 'join', unread: 0, network: '', timestamp: Date.now(), preview: '' }))
  await page.route('**/api/messenger**', route => {
    const url = new URL(route.request().url())
    if (url.pathname.endsWith('/command')) return route.fulfill({ json: { ok: true } })
    return route.fulfill({ json: { snapshot: {
      status: 'ready', error: null, notifications: false, assistantAccess: false,
      session: { homeserver: 'https://matrix.test', userId: '@alice:test', deviceId: 'A' },
      rooms, selectedRoomId: url.searchParams.get('roomId'), typing: [],
      messages: ['Ready for 2.7? 😁 1️⃣', '👍🏽'].map((body, index) => ({
        id: '$sample' + index, body, timestamp: Date.now() - 60000 + index, sender: 'Bob', own: false,
        encrypted: false, unableToDecrypt: false, pending: false, failed: false,
        reactions: index ? [] : [{ key: '👍', count: 1, senders: ['Alice'], own: true }],
      })),
    } } })
  })
  const openPicker = page.getByRole('button', { name: 'Emoji', exact: true })
  const quickThumb = page.getByRole('button', { name: 'Insert 👍', exact: true })
  const composer = page.getByRole('textbox', { name: 'Message', exact: true })
  await page.goto('/src/e2e-fixtures/messenger-gateway.html?roomId=%21teams%3Atest')
  const mixed = page.getByText('Ready for 2.7? 😁 1️⃣', { exact: true })
  const standalone = page.getByText('👍🏽', { exact: true })
  const reaction = page.locator('[data-reaction-emoji]')
  const emojiGlyph = '.messenger-emoji-glyph'
  const checkConversation = async (family: RegExp) => {
    for (const element of [mixed, standalone, reaction, composer]) {
      await expect(element).toHaveCSS('font-family', family)
    }
  }
  await checkConversation(/Jait Fluent Emoji/)
  // Computed CSS alone also passes when Chromium paints a fallback or missing glyph.
  if (page.context().browser()?.browserType().name() === 'chromium') {
    await page.evaluate(() => document.fonts.ready)
    const session = await page.context().newCDPSession(page)
    await session.send('DOM.enable')
    await session.send('CSS.enable')
    const { root } = await session.send('DOM.getDocument')
    for (const [selector, glyphCount] of [
      ['[data-message-id="$sample0"] .messenger-emoji-text', 2],
      ['[data-message-id="$sample1"] .messenger-emoji-text', 1],
      ['[data-reaction-emoji]', 1],
    ] as const) {
      const { nodeId } = await session.send('DOM.querySelector', { nodeId: root.nodeId, selector })
      const { fonts } = await session.send('CSS.getPlatformFontsForNode', { nodeId })
      expect(fonts.find(font => font.familyName === 'Fluent Emoji Color')?.glyphCount, selector).toBe(glyphCount)
    }
    await session.detach()
  }
  await mixed.click({ button: 'right' })
  const toolbar = page.getByRole('toolbar', { name: 'Message reactions' })
  await expect(toolbar.getByText('😡')).toHaveCSS('font-family', /Jait Fluent Emoji/)
  const moreReactions = toolbar.getByRole('button', { name: 'React to message' })
  await expect(moreReactions).toBeInViewport({ ratio: 1 })
  await moreReactions.click()
  const dialog = page.getByRole('dialog')
  await expect(dialog.getByRole('button', { name: 'React with 👍' }).locator(emojiGlyph)).toHaveCSS('font-family', /Jait Fluent Emoji/)
  await expect(dialog.getByRole('button', { name: 'grinsendes Gesicht', exact: true }).locator(emojiGlyph)).toHaveCSS('font-family', /Jait Fluent Emoji/)
  await page.keyboard.press('Escape')
  await expect(dialog).toBeHidden()
  await openPicker.click()
  await expect(page.getByRole('button', { name: 'Insert 😡' })).toBeVisible()
  await expect(quickThumb.locator(emojiGlyph)).toHaveCSS('font-family', /Jait Fluent Emoji/)
  const search = page.getByRole('textbox', { name: 'Search emoji' })
  await search.fill('grinning face')
  const grinning = page.getByRole('button', { name: 'grinsendes Gesicht', exact: true })
  await expect(grinning.locator(emojiGlyph)).toHaveCSS('font-family', /Jait Fluent Emoji/)
  if (await page.evaluate(() => CSS.supports('font-tech(color-COLRv1)'))) {
    const loaded = await page.evaluate(async () => (await document.fonts.load('20px "Jait Fluent Emoji"', '😀')).length)
    expect(loaded).toBeGreaterThan(0)
  }
  await search.clear()
  if (test.info().project.name === 'chromium') {
    await page.screenshot({ path: resolve(shotsDir, 'messenger-teams-emoji-picker.png') })
  }
  await quickThumb.click()
  await expect(composer).toHaveText('👍')

  const back = page.getByRole('button', { name: 'Back to conversations' })
  const services = [
    { name: 'Weekend', service: 'WhatsApp', family: 'Local WhatsApp Emoji' },
    { name: 'Game night', service: 'Discord', family: 'Jait Twemoji' },
    { name: 'Travel', service: 'Telegram', family: 'Jait Device Emoji.*Jait Twemoji' },
  ]
  for (const { name, service, family } of services) {
    if (await back.isVisible()) await back.click()
    await page.getByRole('group', { name: `Conversation ${name}` })
      .getByRole('button', { name: `${name} ${service}` }).click()
    await checkConversation(new RegExp(family))
    await openPicker.click()
    await expect(page.getByRole('button', { name: 'Insert 🙏' })).toBeVisible()
    await expect(quickThumb.locator(emojiGlyph)).toHaveCSS('font-family', new RegExp(family))
    await search.fill('grinning face')
    await expect(grinning.locator(emojiGlyph)).toHaveCSS('font-family', new RegExp(family))
    if (service === 'Discord' && await page.evaluate(() => CSS.supports('font-tech(color-COLRv1)'))) {
      const loaded = await page.evaluate(async () => (await document.fonts.load('20px "Jait Twemoji"', '😀')).length)
      expect(loaded).toBeGreaterThan(0)
    }
    await search.clear()
    if (service !== 'WhatsApp' && test.info().project.name === 'chromium') {
      await expect(grinning).toBeVisible()
      await page.screenshot({ path: resolve(shotsDir, `messenger-${service.toLowerCase()}-emoji-picker.png`) })
    }
    await quickThumb.click()
    await expect(composer).toHaveText('👍')
  }
})
