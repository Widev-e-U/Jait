import { expect, test } from '@playwright/test'
import { resolve } from 'node:path'

const shotsDir = resolve(__dirname, '../../.jait/shots')

test.use({ screenshot: 'off' })

test('Messenger opens at the bottom and animates only live messages', async ({ page }) => {
  const roomId = '!room:test'
  const timestamp = Date.now() - 60_000
  const message = (id: string, body: string, time: number, own = false) => ({
    id, body, timestamp: time, sender: own ? 'Alice' : 'Bob', own,
    encrypted: false, unableToDecrypt: false, pending: false, failed: false,
  })
  const messages = [message('$history', 'Existing message', timestamp)]
  let typing: string[] = []
  await page.route('**/api/messenger**', async route => {
    if (new URL(route.request().url()).pathname.endsWith('/command')) {
      const command = route.request().postDataJSON()
      if (command.action === 'send') {
        messages.push(message('$outgoing', command.text, Date.now(), true))
        return route.fulfill({ json: { eventId: '$outgoing' } })
      }
      return route.fulfill({ json: { ok: true } })
    }
    return route.fulfill({ json: { snapshot: {
      status: 'ready', error: null, notifications: false, assistantAccess: false,
      session: { homeserver: 'https://matrix.test', userId: '@alice:test', deviceId: 'A' },
      rooms: [{ id: roomId, name: 'Bob', membership: 'join', unread: 0, service: 'WhatsApp', network: '', timestamp, preview: 'Existing message' }],
      selectedRoomId: roomId, messages, typing,
    } } })
  })
  await page.addInitScript(() => {
    const animate = Element.prototype.animate
    Element.prototype.animate = function (...args) {
      if (this.hasAttribute('data-message-id')) {
        const record = document.documentElement.dataset
        record.messageAnimations = [...(record.messageAnimations?.split(',') ?? []), this.textContent].join(',')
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
    const row = element.querySelector('[data-message-id]')!
    return element.getBoundingClientRect().bottom - row.getBoundingClientRect().bottom
  })
  expect(historyBottom).toBeLessThan(60)
  expect(await animations()).toBeNull()

  const logHeight = await log.evaluate(element => element.clientHeight)
  typing = ['Bob']
  await notifyChanged()
  await expect(page.getByRole('status').filter({ hasText: 'Bob is typing' })).toBeVisible()
  expect(await log.evaluate(element => element.clientHeight)).toBe(logHeight)
  typing = []

  messages.push(message('$incoming', 'Live incoming message', Date.now()))
  await notifyChanged()
  await expect(log.getByText('Live incoming message')).toBeVisible()
  await expect.poll(animations).toContain('Live incoming message')

  const editor = page.getByRole('textbox', { name: 'Message', exact: true })
  await editor.fill('Live outgoing message')
  await page.getByRole('button', { name: 'Send message', exact: true }).click()
  await expect(log.locator('[data-message-id="$outgoing"]')).toBeVisible()
  await expect.poll(async () => (await animations())?.match(/Live outgoing message/g)?.length).toBe(1)

  await page.emulateMedia({ reducedMotion: 'reduce' })
  messages.push(message('$reduced', 'Reduced motion message', Date.now()))
  await notifyChanged()
  await expect(log.getByText('Reduced motion message')).toBeVisible()
  expect(await animations()).not.toContain('Reduced motion message')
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
    message('$own-second', 'Please include the staging dates too.', 80_000, 'Alice'),
    message('$later', 'The document is updated.', 420_000),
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
  await page.setViewportSize({ width: 440, height: 705 })
  await page.goto('/src/e2e-fixtures/messenger-gateway.html?roomId=%21room%3Atest')
  const log = page.getByRole('log', { name: 'Messages' })
  const row = (id: string) => log.locator(`[data-message-id="${id}"]`)
  await expect(row('$later')).toBeVisible()
  await expect(log.locator('time')).toHaveCount(3)
  await expect(log.getByText('Riley', { exact: true })).toHaveCount(2)
  await expect(log.locator('[data-day-divider]')).toHaveCount(1)
  await expect(row('$own-second').locator('time')).toHaveCount(0)
  const messageOptions = (id: string) => row(id).getByRole('button', { name: 'Message options' })
  const followUp = row('$second').getByText(messages[1].body, { exact: true })
  const options = messageOptions('$second')
  await expect(messageOptions('$first')).toHaveCSS('clip', hasTouch ? 'rect(0px, 0px, 0px, 0px)' : 'auto')
  await expect(options).toHaveCSS('opacity', '0')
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
    await followUp.hover()
    await expect(options).toHaveCSS('opacity', '1')
    await page.mouse.move(0, 0)
    await expect(options).toHaveCSS('opacity', '0')
  }
  await options.focus()
  await page.keyboard.press('Enter')
  await expect(page.getByRole('menuitem', { name: 'Forward' })).toBeVisible()
  await page.keyboard.press('Escape')
})

test('Messenger composer switches emoji artwork with the conversation service', async ({ page }) => {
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
      rooms, selectedRoomId: url.searchParams.get('roomId'), messages: [], typing: [],
    } } })
  })
  const openPicker = page.getByRole('button', { name: 'Emoji', exact: true })
  const quickThumb = page.getByRole('button', { name: 'Insert 👍', exact: true })
  const composer = page.getByRole('textbox', { name: 'Message', exact: true })
  await page.goto('/src/e2e-fixtures/messenger-gateway.html?roomId=%21teams%3Atest')
  await openPicker.click()
  await expect(quickThumb.locator('span')).toHaveCSS('font-family', /Jait Fluent Emoji/)
  const search = page.getByRole('textbox', { name: 'Search emoji' })
  await search.fill('grinning face')
  const grinning = page.getByRole('button', { name: 'grinsendes Gesicht', exact: true })
  await expect(grinning.locator('span')).toHaveCSS('font-family', /Jait Fluent Emoji/)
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
    { name: 'Travel', service: 'Telegram', family: 'Apple Color Emoji.*Jait Twemoji' },
  ]
  for (const { name, service, family } of services) {
    if (await back.isVisible()) await back.click()
    await page.getByRole('group', { name: `Conversation ${name}` })
      .getByRole('button', { name: `${name} ${service}` }).click()
    await openPicker.click()
    await expect(quickThumb.locator('span')).toHaveCSS('font-family', new RegExp(family))
    await search.fill('grinning face')
    await expect(grinning.locator('span')).toHaveCSS('font-family', new RegExp(family))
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
