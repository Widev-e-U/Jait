import path from 'node:path'
import { expectBadgeInkCentered } from './badge-ink'
import { expect, test, type Page } from '@playwright/test'

test.use({ screenshot: 'off' })
async function mount(page: Page, failHistory = false, reactionCount = 1, reactionKey = '❤️', read = false) {
  const calls: any[] = []
  const startOfToday = new Date(); startOfToday.setHours(0, 0, 0, 0)
  const today = startOfToday.getTime()
  const yesterday = today - 86_400_000
  const base = { timestamp: yesterday + 36_000_000, encrypted: true, unableToDecrypt: false, pending: false, failed: false }
  const snapshot = {
    status: 'ready', error: null, notifications: false, assistantAccess: false, hasEarlier: true,
    session: { homeserver: 'https://matrix.test', userId: '@alice:test', deviceId: 'A' },
    rooms: [{ id: '!room:test', name: 'Bob', membership: 'join', unread: 0, encrypted: true, service: 'WhatsApp', network: '', timestamp: 1, preview: 'Hello' }],
    messages: [
      { ...base, id: '$one', sender: 'Bob', body: 'Incoming message', own: false, timestamp: yesterday + 43_200_000, reactions: [{ key: reactionKey, count: reactionCount, own: false, senders: ['Bob'] }] },
      { ...base, id: '$two', sender: 'Alice', body: 'My message', own: true, timestamp: today + 60_000, reactions: [], readBy: read ? [{ userId: '@bob:test', name: 'Bob', timestamp: today + 90_000, exact: true }] : [] },
      { ...base, id: '$image', sender: 'Bob', body: 'photo.png', own: false, timestamp: today + 120_000, attachment: { url: 'mxc://test/photo', name: 'photo.png', mime: 'image/png', image: true }, reactions: [{ key: '❤️', count: 1, own: false, senders: ['Bob'] }] },
    ],
  }
  await page.route('**/api/messenger**', async route => {
    const url = new URL(route.request().url())
    if (url.pathname.endsWith('/command')) {
      const cmd = route.request().postDataJSON(); calls.push(cmd)
      if (cmd.action === 'earlier') {
        if (failHistory) return route.fulfill({ status: 502, json: { error: 'private server error' } })
        snapshot.messages.unshift({ ...base, id: '$old', sender: 'Bob', body: 'Older message', own: false, reactions: [] } as any)
        snapshot.hasEarlier = false
      }
      if (cmd.action === 'edit') Object.assign(snapshot.messages.find(m => m.id === cmd.eventId)!, { body: cmd.text, edited: true })
      if (cmd.action === 'react') {
        const m = snapshot.messages.find(m => m.id === cmd.eventId)!
        const own = m.reactions?.some(r => r.key === cmd.key && r.own)
        m.reactions = own ? [] : [{ key: cmd.key, count: 1, own: true, senders: ['You'] }]
      }
      if (cmd.action === 'remove') snapshot.rooms = []
      return route.fulfill({ json: { ok: true } })
    }
    if (url.pathname.endsWith('/media')) return route.fulfill({ json: { data: 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+aZksAAAAASUVORK5CYII=' } })
    return route.fulfill({ json: { snapshot: { ...snapshot, selectedRoomId: url.searchParams.get('roomId') } } })
  })
  await page.goto('/src/e2e-fixtures/messenger-gateway.html?roomId=%21room%3Atest', { waitUntil: 'domcontentloaded' })
  await expect(page.getByRole('log', { name: 'Messages' })).toContainText('Incoming message')
  return calls
}

for (const width of [1280, 390, 320]) {
  test('Messenger bubbles and inline images at ' + width, async ({ page }) => {
    await page.setViewportSize({ width, height: 900 })
    await mount(page)
    const incoming = page.locator('[data-message-id="$one"] [data-messenger-bubble]')
    const own = page.locator('[data-message-id="$two"] [data-messenger-bubble]')
    await expect(incoming).toBeVisible()
    await expect(own).toBeVisible()
    const sender = (await incoming.locator('..').getByText('Bob', { exact: true }).boundingBox())!
    const bubble = (await incoming.boundingBox())!
    expect(sender.y + sender.height).toBeLessThanOrEqual(bubble.y)
    const body = (await incoming.getByText('Incoming message', { exact: true }).boundingBox())!
    const reaction = (await incoming.locator('..').locator('[data-reaction-pills] button').boundingBox())!
    expect(reaction.y).toBeGreaterThan(body.y + body.height)
    expect(await incoming.evaluate(el => getComputedStyle(el).backgroundColor)).not.toBe('rgba(0, 0, 0, 0)')
    await expect(page.getByRole('img', { name: 'photo.png' })).toBeVisible()
    await expect(page.getByRole('button', { name: /forward/i })).toHaveCount(0)
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true)
    await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/messenger-bubbles-' + width + '.png') })
  })
}

test('Outgoing message status uses compact checks and retains read details', async ({ page }) => {
  await mount(page)
  const own = page.locator('[data-message-id="$two"]')
  const status = own.getByRole('img', { name: 'Sent', exact: true })
  await expect(status).toBeVisible()
  const bubble = (await own.locator('[data-messenger-bubble]').boundingBox())!
  const timestamp = (await own.locator('time').boundingBox())!
  const indicator = (await status.boundingBox())!
  expect(timestamp.y + timestamp.height).toBeLessThanOrEqual(bubble.y)
  expect(indicator.x).toBeGreaterThanOrEqual(bubble.x + bubble.width)
  expect(indicator.y + indicator.height).toBeLessThanOrEqual(bubble.y + bubble.height)
  await expect(own).not.toContainText('Sent')
  await mount(page, false, 1, '❤️', true)
  const receipt = own.getByRole('button', { name: 'Read; show receipts' })
  await expect(receipt).toBeVisible()
  await expect(own).not.toContainText('Seen')
  await receipt.click()
  await expect(page.getByText('Bob', { exact: true }).last()).toBeVisible()
  await expect(page.getByText(/Read at/)).toBeVisible()
})

test('React, remove reaction, and edit own message', async ({ page }) => {
  const calls = await mount(page)
  const own = page.locator('[data-message-id="$two"]')
  await own.locator('p').last().click({ button: 'right' })
  await page.getByRole('toolbar', { name: 'Message reactions' }).getByRole('button', { name: 'React to message' }).click()
  await page.getByRole('dialog').getByRole('button', { name: 'React with 👍' }).click()
  const reaction = own.locator('[data-reaction-pills]').getByRole('button', { name: '👍 reaction by You', exact: true })
  await expect(reaction).toHaveAttribute('aria-pressed', 'true')
  await expect(reaction).toContainText('👍')
  await reaction.click()
  await expect(reaction).toHaveCount(0)
  await own.locator('[data-messenger-bubble]').hover()
  await own.getByRole('button', { name: 'Message options' }).click()
  await page.getByRole('menuitem', { name: 'Edit message' }).click()
  await own.getByRole('textbox', { name: 'Edit message' }).fill('Updated message')
  await own.getByRole('button', { name: 'Save' }).click()
  await expect(own).toContainText('Updated message')
  const edited = (await own.getByText('Edited', { exact: true }).boundingBox())!
  const bubble = (await own.locator('[data-messenger-bubble]').boundingBox())!
  expect(edited.y + edited.height).toBeLessThanOrEqual(bubble.y)
  expect(calls.filter(c => c.action === 'react')).toHaveLength(2)
  expect(calls).toContainEqual({ action: 'edit', roomId: '!room:test', eventId: '$two', text: 'Updated message' })
})

test('Edit box keeps the bubble width and its controls stay inside', async ({ page }) => {
  await mount(page)
  const own = page.locator('[data-message-id="$two"]')
  const bubble = own.locator('[data-messenger-bubble]')
  const editor = own.getByRole('textbox', { name: 'Edit message' })
  const save = own.getByRole('button', { name: 'Save' })
  const cancel = own.getByRole('button', { name: 'Cancel' })
  const startEdit = async () => {
    await own.locator('[data-messenger-bubble]').hover()
    await own.getByRole('button', { name: 'Message options' }).click()
    await page.getByRole('menuitem', { name: 'Edit message' }).click()
    await expect(editor).toBeVisible()
  }
  // A short message gets only the width it needs, and Save and Cancel still fit inside it.
  await startEdit()
  const shortBubble = (await bubble.boundingBox())!
  for (const control of [editor, save, cancel]) {
    const box = (await control.boundingBox())!
    expect(box.x).toBeGreaterThanOrEqual(shortBubble.x)
    expect(box.x + box.width).toBeLessThanOrEqual(shortBubble.x + shortBubble.width)
  }
  await cancel.click()

  // A full-width message keeps that width while it is edited.
  await startEdit()
  await editor.fill('This message is long enough to wrap onto several lines inside the bubble, so the bubble sits at its full width.')
  await save.click()
  await expect(own).toContainText('Edited')
  const sent = (await bubble.boundingBox())!
  await startEdit()
  const editing = (await bubble.boundingBox())!
  const box = (await editor.boundingBox())!
  expect(Math.abs(editing.width - sent.width)).toBeLessThan(1)
  expect(box.x).toBeGreaterThanOrEqual(editing.x)
  expect(box.x + box.width).toBeLessThanOrEqual(editing.x + editing.width)
  expect(box.width).toBeGreaterThan(editing.width - 30)
})

test('Day dividers label today and yesterday', async ({ page }) => {
  await mount(page)
  const dividers = page.locator('[data-day-divider]')
  await expect(dividers).toHaveCount(2)
  await expect(dividers.first()).toHaveText(/yesterday|gestern/i)
  await expect(dividers.last()).toHaveText(/today|heute/i)
  // Same-day messages share one divider.
  await expect(page.locator('[data-message-id="$image"] [data-day-divider]')).toHaveCount(0)
})

test('Reaction row opens at the pointer and on a stationary finger hold', async ({ page }) => {
  await mount(page)
  const own = page.locator('[data-message-id="$two"]')
  const bar = page.getByRole('toolbar', { name: 'Message reactions' })
  const body = own.locator('p').last()
  if ((page.viewportSize()?.width ?? 1280) >= 768) {
    await body.hover()
    await page.waitForTimeout(650) // Past the compact layout's hover delay.
    await expect(bar).toHaveCount(0)
  }
  const box = (await body.boundingBox())!
  await body.click({ button: 'right', position: { x: 5, y: 5 } })
  await expect(bar).toBeVisible()
  await expect(page.getByLabel('Message actions')).toContainText('Forward')
  await expect(bar.getByText('🙏')).toHaveCSS('font-family', /Local WhatsApp Emoji/)
  const barBox = (await page.locator('[data-reaction-bar]').boundingBox())!
  expect(Math.abs(barBox.x - Math.max(4, Math.min(box.x + 5, (page.viewportSize()?.width ?? 1280) - barBox.width - 4)))).toBeLessThan(3)
  expect(Math.abs(barBox.y - (box.y + 5))).toBeLessThan(3)
  await expect(bar.getByRole('button')).toHaveCount(7)
  await page.keyboard.press('Escape')
  await expect(bar).toHaveCount(0)

  await page.mouse.move(0, 0)
  const incoming = page.locator('[data-message-id="$one"] p').last()
  await incoming.dispatchEvent('pointerdown', { pointerType: 'touch', isPrimary: true, clientX: 100, clientY: 100 })
  await incoming.dispatchEvent('pointermove', { pointerType: 'touch', clientX: 100, clientY: 120 })
  await page.waitForTimeout(500)
  await expect(bar).toHaveCount(0)
  await incoming.dispatchEvent('pointerdown', { pointerType: 'touch', isPrimary: true, clientX: 100, clientY: 100 })
  await expect(bar).toBeVisible()
  await incoming.dispatchEvent('pointerup', { pointerType: 'touch' })
  await page.keyboard.press('Escape')
  await expect(bar).toHaveCount(0)
})


test('Reply actions and a right swipe focus the message editor', async ({ page }) => {
  await mount(page)
  const incoming = page.locator('[data-message-id="$one"]')
  const editor = page.getByRole('textbox', { name: 'Message', exact: true })
  await incoming.locator('[data-messenger-bubble]').hover()
  await incoming.getByRole('button', { name: 'Message options' }).click()
  await page.getByRole('menuitem', { name: 'Reply', exact: true }).click()
  await expect(page.locator('[data-reply-preview]')).toContainText('Incoming message')
  await expect(editor).toBeFocused()
  await page.getByRole('button', { name: 'Cancel reply' }).click()
  const body = incoming.locator('p').last()
  await page.evaluate(() => { (window as any).__vibrations = []; Object.defineProperty(navigator, 'vibrate', { configurable: true, value: (duration: number) => { (window as any).__vibrations.push(duration); return true } }) })
  await expect(body).toHaveCSS('user-select', 'none')
  await body.dispatchEvent('pointerdown', { pointerType: 'touch', clientX: 100, clientY: 100 })
  await body.dispatchEvent('pointermove', { pointerType: 'touch', clientX: 180, clientY: 102 })
  await expect(incoming.locator('[data-messenger-bubble]').locator('..')).toHaveCSS('transform', 'matrix(1, 0, 0, 1, 44, 0)')
  await body.dispatchEvent('pointermove', { pointerType: 'touch', clientX: 185, clientY: 102 })
  expect(await page.evaluate(() => (window as any).__vibrations)).toEqual([10])
  await body.dispatchEvent('pointerup', { pointerType: 'touch', clientX: 185, clientY: 102 })
  await expect(page.locator('[data-reply-preview]')).toContainText('Incoming message')
  await expect(editor).toBeFocused()
  await page.getByRole('button', { name: 'Cancel reply' }).click()
  await body.hover()
  await expect(page.getByLabel('Message actions')).toBeVisible()
  await page.getByLabel('Message actions').getByRole('button', { name: 'Reply', exact: true }).click()
  await expect(editor).toBeFocused()
})

test('Chat options remove conversation with clear confirmation', async ({ page }) => {
  const calls = await mount(page)
  await page.getByRole('button', { name: 'Conversation options', exact: true }).click()
  await expect(page.getByRole('menuitem', { name: /Mark as unread/ })).toBeVisible()
  await expect(page.getByRole('menuitem', { name: /Search messages/ })).toBeVisible()
  await page.getByRole('menuitem', { name: 'Remove conversation' }).click()
  await expect(page.getByRole('dialog')).toContainText('leave')
  await page.getByRole('button', { name: 'Remove', exact: true }).click()
  await expect(page.getByRole('group', { name: 'Conversation Bob' })).toHaveCount(0)
  expect(calls).toContainEqual({ action: 'remove', roomId: '!room:test' })
})

test('History loads older messages and stops at exhaustion', async ({ page }) => {
  const calls = await mount(page)
  const log = page.getByRole('log', { name: 'Messages' })
  await log.evaluate(el => { el.scrollTop = 0; el.dispatchEvent(new Event('scroll')) })
  await expect(log).toContainText('Older message')
  await expect(page.getByRole('button', { name: 'Load earlier messages' })).toHaveCount(0)
  expect(calls.filter(c => c.action === 'earlier')).toHaveLength(1)
})

test('Failed edits keep the text available for retry', async ({ page }) => {
  await mount(page)
  await page.route('**/api/messenger/command', route => route.request().postDataJSON().action === 'edit'
    ? route.fulfill({ status: 400, json: { error: 'Rejected' } }) : route.fallback())
  const own = page.locator('[data-message-id="$two"]')
  await own.locator('[data-messenger-bubble]').hover()
  await own.getByRole('button', { name: 'Message options' }).click()
  await page.getByRole('menuitem', { name: 'Edit message' }).click()
  await own.getByRole('textbox', { name: 'Edit message' }).fill('Keep my edit')
  await own.getByRole('button', { name: 'Save' }).click()
  await expect(own.getByRole('alert')).toContainText('Could not update')
  await expect(own.getByRole('textbox', { name: 'Edit message' })).toHaveValue('Keep my edit')
})

test('Search messages from the mobile chat menu reveals the search field', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 900 })
  await mount(page)
  await page.getByRole('button', { name: 'Conversation options', exact: true }).click()
  await page.getByRole('menuitem', { name: 'Search messages', exact: true }).click()
  await expect(page.getByRole('textbox', { name: 'Search conversations and messages' })).toBeVisible()
  await expect(page.getByRole('textbox', { name: 'Search conversations and messages' })).toBeFocused()
})


test('History failures show one notification, pause automatic loads, and allow retry', async ({ page }) => {
  const calls = await mount(page, true)
  const notification = page.locator('[data-sonner-toast]:not([data-removed="true"])').filter({ hasText: 'Could not load earlier messages' })
  await expect(notification).toBeVisible()
  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/messenger-error-notification.png') })
  await expect(page.getByRole('log', { name: 'Messages' })).toContainText('Incoming message')
  await expect(page.getByRole('button', { name: 'Load earlier messages' })).toHaveCount(0)
  await expect(notification).not.toContainText('private server error')
  expect(calls.filter(c => c.action === 'earlier')).toHaveLength(1)
  await notification.getByRole('button', { name: 'Retry', exact: true }).click()
  await expect.poll(() => calls.filter(c => c.action === 'earlier').length).toBe(2)
  await expect(notification).toBeVisible()
  await notification.getByRole('button', { name: 'Close toast' }).click()
  await expect(notification).toHaveCount(0)
  await expect(page.getByRole('button', { name: 'Dismiss error' })).toHaveCount(0)
})


for (const count of [1, 3]) {
  test(`reaction badge is ${count === 1 ? 'a centered circle' : 'a pill with a count'}`, async ({ page }) => {
    await mount(page, false, count)
    const reaction = page.locator('[data-message-id="$one"] [data-reaction-pills]').getByRole('button')
    await expect(reaction).toBeVisible()
    const bounds = await reaction.boundingBox()
    if (count === 1) {
      expect(bounds!.width).toBe(bounds!.height)
      await expect(reaction).not.toContainText('1')
    } else {
      expect(bounds!.width).toBeGreaterThan(bounds!.height)
      await expect(reaction).toContainText(String(count))
    }
    await expectBadgeInkCentered(reaction, 'reaction', 'reaction-' + count)
    await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/messenger-reaction-count-' + count + '.png') })
  })
}


for (const emoji of ['👍', '😂', '🔥']) {
  test(`reaction glyph ink is centered for ${emoji}`, async ({ page }) => {
    await mount(page, false, 1, emoji)
    const reaction = page.locator('[data-message-id="$one"] [data-reaction-pills]').getByRole('button')
    await expect(reaction).toBeVisible()
    await expectBadgeInkCentered(reaction, 'reaction', 'emoji-' + emoji.codePointAt(0)!.toString(16))
  })
}


test('image reactions overlap the bottom-left edge like text messages', async ({ page }) => {
  await mount(page)
  const image = page.locator('[data-message-id="$image"]')
  const bubble = (await image.locator('[data-messenger-bubble]').boundingBox())!
  const reaction = (await image.locator('[data-reaction-pills] button').boundingBox())!
  const textBubble = (await page.locator('[data-message-id="$one"] [data-messenger-bubble]').boundingBox())!
  const textReaction = (await page.locator('[data-message-id="$one"] [data-reaction-pills] button').boundingBox())!
  expect(Math.abs((reaction.x - bubble.x) - (textReaction.x - textBubble.x))).toBeLessThan(1)
  expect(reaction.x + reaction.width).toBeLessThan(bubble.x + bubble.width / 2)
  expect(Math.abs((reaction.y + reaction.height / 2) - (bubble.y + bubble.height))).toBeLessThan(1)
})

test('Reactions appear before saving and roll back on failure', async ({ page }) => {
  await mount(page)
  let release!: () => void
  const delayed = new Promise<void>(resolve => { release = resolve })
  await page.route('**/api/messenger/command', async route => {
    if (route.request().postDataJSON().action !== 'react') return route.fallback()
    await delayed
    await route.fulfill({ status: 502, json: { error: 'offline' } })
  })
  const message = page.locator('[data-message-id="$one"]')
  await message.locator('[data-messenger-bubble]').click({ button: 'right' })
  const toolbar = page.getByRole('toolbar', { name: 'Message reactions' })
  await toolbar.getByRole('button', { name: 'React with ❤️' }).click()
  const pill = message.locator('[data-reaction-pills] button')
  await expect(toolbar).toBeHidden()
  await expect(pill).toHaveAttribute('aria-pressed', 'true')
  await expect(pill).toContainText('2')
  release()
  await expect(message.getByRole('alert')).toContainText('Could not update your reaction')
  await expect(pill).toHaveAttribute('aria-pressed', 'false')
  await expect(pill).toHaveAccessibleName('❤️ reaction by Bob')
})

test('A newly added emoji stays centered after growing', async ({ page }) => {
  await mount(page)
  const message = page.locator('[data-message-id="$two"]')
  await message.locator('[data-messenger-bubble]').click({ button: 'right' })
  const choice = page.getByRole('button', { name: 'React with 😂' })
  await choice.click()
  await page.mouse.move(0, 0)
  const pill = message.locator('[data-reaction-pills] button')
  await expect(pill).toHaveAttribute('aria-pressed', 'true')
  await pill.evaluate(element => Promise.all(element.getAnimations({ subtree: true }).map(animation => animation.finished)).then(() => {}))
  await expectBadgeInkCentered(pill, 'reaction', 'after-growth')
})
