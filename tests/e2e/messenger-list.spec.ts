import { readFileSync } from 'node:fs'
import path from 'node:path'
import { expectBadgeInkCentered } from './badge-ink'
import { expect, test, type Page } from '@playwright/test'

// Keep output in the project's review folders.
test.use({ screenshot: 'off' })
const png = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+aZksAAAAASUVORK5CYII='

async function mount(page: Page, presence = false, typing = false, services: string[] = []) {
  const avatar = typing
    ? readFileSync(path.resolve(__dirname, '../../packages/ui-shared/assets/agent-avatars/pixel.png'), 'base64')
    : png
  const state = { user: '@alice:test', avatar: 'mxc://test/avatar-v1', unread: 2, teamsInvite: false, hidden: new Set<string>(), commands: [] as any[], requests: [] as string[] }
  await page.route('**/api/messenger**', async route => {
    const url = new URL(route.request().url())
    if (url.pathname.endsWith('/command')) {
      const command = route.request().postDataJSON()
      state.commands.push(command)
      // The gateway stores hidden state in account data, so the next snapshot reports it.
      if (command.action === 'hide') state.hidden.add(command.roomId)
      if (command.action === 'unhide') state.hidden.delete(command.roomId)
      return route.fulfill({ json: { ok: true } })
    }
    if (url.pathname.endsWith('/search')) return route.fulfill({ json: { results: [] } })
    if (url.pathname.endsWith('/media')) {
      state.requests.push(route.request().postDataJSON().url)
      return route.fulfill({ json: { data: avatar } })
    }
    const roomId = url.searchParams.get('roomId')
    return route.fulfill({ json: { snapshot: {
      status: 'ready', error: null, notifications: false, assistantAccess: false, hasEarlier: false,
      session: { homeserver: 'https://matrix.test', userId: state.user, deviceId: 'A' },
      selectedRoomId: roomId, typing: roomId === '!alice:test' ? (typing ? ['Alice', 'Bob'] : ['Bob']) : [],
      messages: presence && roomId === '!group:test' ? [
        { id: '$one', sender: 'Bob', senderId: '@bob:test', senderPresence: 'offline', body: 'Checking in', timestamp: 1 },
        { id: '$two', sender: 'Carol', senderId: '@carol:test', body: 'Hello', timestamp: 2 },
      ].map(message => ({ own: false, encrypted: false, unableToDecrypt: false, pending: false, failed: false, ...message })) : [],
      rooms: [
        { id: '!alice:test', name: 'Alice', service: 'WhatsApp', network: 'Personal', membership: 'join', encrypted: true, unread: state.unread, timestamp: 2, preview: 'Firewall ready', avatarUrl: state.avatar, hidden: state.hidden.has('!alice:test'), ...(typing ? { typing: ['Bob'] } : {}), ...(presence || typing ? { peer: { userId: '@alice-other:test', name: 'Alice', presence: 'unavailable' } } : {}) },
        { id: '!bob:test', name: 'Bob', service: 'Teams', network: 'Work', membership: state.teamsInvite ? 'invite' : 'join', encrypted: true, unread: 0, timestamp: 1, preview: 'See you tomorrow', hidden: state.hidden.has('!bob:test'), peer: { userId: '@bob:test', name: 'Bob', avatarUrl: state.avatar, ...(presence ? { presence: 'offline' } : {}) } },
        ...(presence ? [{ id: '!group:test', name: 'Project group', service: 'Teams', network: 'Work', membership: 'join', encrypted: true, unread: 0, timestamp: 3, preview: 'Hello' }] : []),
        ...services.map((service, index) => ({
          id: `!provider-${index}:test`, name: `${service} group`, service, network: 'Personal',
          membership: 'join', encrypted: false, unread: 0, timestamp: 0,
        })),
      ],
    } } })
  })
  await page.goto('/src/e2e-fixtures/messenger-gateway.html?roomId=%21alice%3Atest')
  return state
}

async function expectAvatars(page: Page) {
  // Avatars are decorative (alt=""); provider logos in the header and rows are named after their service.
  const avatars = page.getByRole('complementary', { name: 'Conversations' }).locator('img[alt=""]')
  await expect(avatars).toHaveCount(2)
  await expect.poll(() => avatars.evaluateAll(images => images.every(image => (image as HTMLImageElement).naturalWidth > 0))).toBe(true)
}

for (const width of [390, 1280]) {
  test(`chat list caches avatars across reloads and stays compact at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 900 })
    const state = await mount(page)
    // Open the list on small screens.
    if (width < 768) await page.getByRole('button', { name: 'Back to conversations' }).click()
    await expectAvatars(page)
    expect(state.requests).toEqual(['mxc://test/avatar-v1'])
    const row = page.getByRole('group', { name: 'Conversation Alice' })
    const bounds = await row.boundingBox()
    expect(bounds!.height).toBeCloseTo(50, 0)
    const name = await row.getByText('Alice', { exact: true }).boundingBox()
    // Rows show the provider logo (its alt text is the service name), not a text label.
    const service = await row.getByRole('img', { name: 'WhatsApp', exact: true }).boundingBox()
    expect(service!.x).toBeGreaterThan(name!.x + name!.width)
    expect(Math.abs(service!.y + service!.height / 2 - name!.y - name!.height / 2)).toBeLessThan(1)
    const unreadBadge = row.getByLabel('2 unread messages', { exact: true })
    await expect(unreadBadge).toHaveCSS('text-align', 'center')
    const unread = await unreadBadge.boundingBox()
    await expectBadgeInkCentered(unreadBadge, 'count', 'unread-' + width)
    expect(unread!.width).toBe(unread!.height)
    expect(Math.abs(unread!.y + unread!.height / 2 - bounds!.y - bounds!.height / 2)).toBeLessThan(1)
    await expect(row).toContainText('Firewall ready')
    await expect(row.getByRole('img', { name: 'WhatsApp', exact: true })).toBeVisible()
    await page.reload()
    await expectAvatars(page)
    expect(state.requests).toEqual(['mxc://test/avatar-v1'])
    await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/messenger-compact-list-' + width + '.png') })
  })
}

test.describe('Messenger touch controls', () => {
  test.use({ hasTouch: true })

  test('keeps search and the filter menu reachable when service chips overflow', async ({ page }) => {
    await page.setViewportSize({ width: 320, height: 750 })
    await mount(page, false, false, ['Discord', 'Signal', 'Telegram', 'Slack'])
    await page.getByRole('button', { name: 'Back to conversations' }).tap()

    const search = page.getByRole('textbox', { name: 'Search conversations and messages' })
    await expect(search).toHaveCSS('font-size', '16px')
    await search.tap()
    await expect(search).toBeFocused()
    await search.pressSequentially('Alice')
    await expect(search).toHaveValue('Alice')
    const clear = page.getByRole('button', { name: 'Clear search', exact: true })
    await expect(clear).toHaveCSS('width', '44px')
    await clear.tap()
    await expect(search).toHaveValue('')
    await expect(page.getByRole('button', { name: 'Options for Alice' })).toHaveCSS('width', '44px')

    const filters = page.getByRole('group', { name: 'Filter conversations' })
    const more = filters.getByRole('button', { name: 'More filters' })
    await expect(filters.getByRole('button', { name: 'Slack' })).not.toBeInViewport()
    await expect(more).toBeInViewport({ ratio: 1 })
    await expect(more).toHaveCSS('width', '44px')
    await expect(more).toHaveCSS('height', '44px')
    await more.tap()
    await page.getByRole('menuitem', { name: 'Groups' }).tap()
    await expect(filters.getByRole('button', { name: 'Groups', pressed: true })).toBeInViewport({ ratio: 1 })

    await page.setViewportSize({ width: 390, height: 844 })
    await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/design-followup/messenger-mobile.png') })
  })
})

test('resizes the conversation list by keyboard and pointer and keeps the final width', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 })
  await mount(page)
  const resize = page.getByRole('separator', { name: 'Resize conversations panel' })
  await resize.press('ArrowRight')
  await expect(resize).toHaveAttribute('aria-valuenow', '332')

  const handle = (await resize.boundingBox())!
  const x = handle.x + handle.width / 2
  const y = handle.y + handle.height / 2
  await page.mouse.move(x, y)
  await page.mouse.down()
  await page.mouse.move(x + 40, y, { steps: 5 })
  await expect(resize).toHaveAttribute('aria-valuenow', '372')
  await page.mouse.up()
  await expect(page.locator('html')).not.toHaveClass(/is-dragging-col-resize/)

  await page.reload()
  await expect(resize).toHaveAttribute('aria-valuenow', '372')
})

test('avatar cache separates Matrix accounts and picks up new picture URLs', async ({ page }) => {
  const state = await mount(page)
  await expectAvatars(page)
  state.user = '@other:test'
  await page.reload()
  await expectAvatars(page)
  expect(state.requests).toEqual(['mxc://test/avatar-v1', 'mxc://test/avatar-v1'])
  state.avatar = 'mxc://test/avatar-v2'
  await page.reload()
  await expectAvatars(page)
  expect(state.requests.at(-1)).toBe('mxc://test/avatar-v2')
  expect(state.requests).toHaveLength(3)
})

test('avatars still load when browser cache storage is unavailable', async ({ page }) => {
  await page.addInitScript(() => {
    Object.defineProperty(window, 'caches', { get() { throw new Error('Cache storage disabled') } })
  })
  const state = await mount(page)
  await expectAvatars(page)
  expect(state.requests).toHaveLength(1)
})


test('the conversation and three-dot menu share one hover and selected background', async ({ page }) => {
  await mount(page)
  const selected = page.getByRole('group', { name: 'Conversation Alice', includeHidden: true })
  const hovered = page.getByRole('group', { name: 'Conversation Bob', includeHidden: true })
  const hasUniformBackground = (row: typeof selected) => row.evaluate(element => {
    const background = getComputedStyle(element).backgroundColor
    const effectiveBackground = (button: Element) => {
      let current: Element | null = button
      while (current) {
        const color = getComputedStyle(current).backgroundColor
        if (color !== 'rgba(0, 0, 0, 0)' && color !== 'transparent') return color
        current = current.parentElement
      }
      return 'transparent'
    }
    return background !== 'rgba(0, 0, 0, 0)' && [...element.querySelectorAll('button')].every(button => effectiveBackground(button) === background)
  })
  await page.mouse.move(1, 1)
  await expect.poll(() => hasUniformBackground(selected)).toBe(true)
  await hovered.getByRole('button').first().hover()
  await expect.poll(() => hasUniformBackground(hovered)).toBe(true)
  const menu = hovered.getByRole('button', { name: 'Options for Bob', includeHidden: true })
  await menu.hover()
  await expect.poll(() => hasUniformBackground(hovered)).toBe(true)
  const panel = await page.getByRole('complementary', { name: 'Conversations' }).boundingBox()
  await page.screenshot({
    path: path.resolve(__dirname, '../../.jait/shots/messenger-shared-row-background.png'),
    clip: { ...panel!, height: Math.min(panel!.height, 200) },
  })
  await menu.click()
  await expect(page.getByRole('menu')).toBeVisible()
  await page.mouse.move(1, 1)
  await expect(menu).toHaveAttribute('data-state', 'open')
  await expect.poll(() => hasUniformBackground(hovered)).toBe(true)
  await expect.poll(() => hasUniformBackground(selected)).toBe(true)
})

test('large unread counts keep a centered pill badge', async ({ page }) => {
  const state = await mount(page)
  state.unread = 123
  await page.reload()
  const badge = page.getByRole('group', { name: 'Conversation Alice' }).getByLabel('123 unread messages', { exact: true })
  await expect(badge).toHaveText('99+')
  const bounds = await badge.boundingBox()
  // Three characters widen the single-digit circle into a pill: fully rounded, wider than tall, ink still centered.
  await expect(badge).toHaveCSS('border-top-left-radius', '9999px')
  expect(bounds!.width).toBeGreaterThan(bounds!.height)
  await expectBadgeInkCentered(badge, 'count', 'unread-99')
})

test('hidden chats stay out of the inbox and can be restored', async ({ page }) => {
  await mount(page)
  await page.getByRole('button', { name: 'Options for Alice' }).click()
  await page.getByRole('menuitem', { name: 'Hide chat' }).click()
  await expect(page.getByRole('group', { name: 'Conversation Alice' })).toHaveCount(0)
  await page.reload()
  await page.getByRole('button', { name: 'More filters' }).click()
  await page.getByRole('menuitem', { name: /^Hidden/ }).click()
  await expect(page.getByRole('group', { name: 'Conversation Alice' })).toBeVisible()
  await page.getByRole('button', { name: 'Options for Alice' }).click()
  await page.getByRole('menuitem', { name: 'Unhide chat' }).click()
  await expect(page.getByRole('group', { name: 'Conversation Alice' })).toHaveCount(0)
  await page.getByRole('button', { name: /^Hidden/ }).click()
  await expect(page.getByRole('group', { name: 'Conversation Alice' })).toBeVisible()
})

test('opening a recognized Teams invitation joins it', async ({ page }) => {
  const state = await mount(page)
  state.teamsInvite = true
  await page.reload()
  await page.getByRole('group', { name: 'Conversation Bob' }).getByRole('button').first().click()
  await expect.poll(() => state.commands.some(command => command.action === 'join' || command.type === 'join' || command.command === 'join')).toBe(true)
})

test('provider icons open settings while provider chips filter conversations', async ({ page }) => {
  await mount(page)
  const filters = page.getByRole('group', { name: 'Filter conversations' })
  const settings = page.getByRole('group', { name: 'Provider settings' })
  await settings.getByRole('button', { name: /WhatsApp:/ }).click()
  await expect(page.getByRole('group', { name: 'Conversation Alice' })).toBeVisible()
  await expect(page.getByRole('group', { name: 'Conversation Bob' })).toBeVisible()
  await expect(page.getByRole('combobox', { name: 'My status', exact: true })).toBeVisible()
  await page.keyboard.press('Escape')
  await filters.getByRole('button', { name: 'Teams', exact: true }).click()
  await expect(page.getByRole('group', { name: 'Conversation Alice' })).toHaveCount(0)
  await expect(page.getByRole('group', { name: 'Conversation Bob' })).toBeVisible()
  await expect(filters.getByRole('button', { name: 'Teams', exact: true })).toHaveAttribute('aria-pressed', 'true')
  await settings.getByRole('button', { name: /WhatsApp:/ }).click()
  await expect(page.getByRole('group', { name: 'Conversation Alice' })).toHaveCount(0)
  await page.keyboard.press('Escape')
  await filters.getByRole('button', { name: 'Teams', exact: true }).click()
  await expect(page.getByRole('group', { name: 'Conversation Alice' })).toBeVisible()
})

test('typing indicator follows the room and drafts survive switching', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 800 })
  await mount(page, false, true)
  const alice = page.getByRole('group', { name: 'Conversation Alice' })
  const listTyping = alice.getByRole('status')
  const composer = page.locator('[data-conversation-composer]')
  const chatTyping = composer.getByRole('status').filter({ hasText: 'Alice, Bob are typing' })
  const editor = composer.locator('[contenteditable="true"]')

  await expect(listTyping).toHaveText('typing')
  const listDots = listTyping.locator('[data-typing-dots] > span')
  const chatDots = chatTyping.locator('[data-typing-dots] > span')
  for (const dots of [listDots, chatDots]) {
    await expect(dots).toHaveCount(3)
    for (const [index, delay] of ['0s', '0.12s', '0.24s'].entries()) {
      await expect(dots.nth(index)).toHaveCSS('animation-name', 'bounce')
      await expect(dots.nth(index)).toHaveCSS('animation-delay', delay)
    }
  }
  const photo = chatTyping.getByTitle('Alice').locator('img')
  const initials = chatTyping.getByTitle('Bob').getByText('BO', { exact: true })
  await expect(photo).toBeVisible()
  await expect(initials).toBeVisible()
  await expect(chatTyping.locator('.sr-only')).toHaveText('Alice, Bob are typing')
  const frame = composer.getByTestId('chat-composer')
  const frameTop = (await frame.boundingBox())!.y
  const photoBounds = (await photo.boundingBox())!
  const dotsBounds = (await chatTyping.locator('[data-typing-dots]').boundingBox())!
  expect(photoBounds.y).toBeLessThan(frameTop)
  expect(photoBounds.y + photoBounds.height).toBeGreaterThan(frameTop)
  expect(dotsBounds.y + dotsBounds.height).toBeLessThan(frameTop)
  const photoIsCovered = await photo.evaluate(image => {
    const { left, width, bottom } = image.getBoundingClientRect()
    const hit = document.elementFromPoint(left + width / 2, bottom - 1)
    return Boolean(hit?.closest('[data-testid="chat-composer"]'))
  })
  expect(photoIsCovered).toBe(true)

  await page.emulateMedia({ reducedMotion: 'reduce' })
  await expect(listDots.first()).toHaveCSS('animation-name', 'none')
  await expect(chatDots.first()).toHaveCSS('animation-name', 'none')

  await editor.fill('Draft for Alice')
  await page.getByRole('group', { name: 'Conversation Bob' }).click()
  await expect(chatTyping).toHaveCount(0)
  await expect(listTyping).toBeVisible()
  await editor.fill('Draft for Bob')
  await alice.click()
  await expect(editor).toHaveText('Draft for Alice')
  await expect(chatTyping).toBeVisible()

  await editor.fill('')
  for (const width of [390, 320]) {
    await page.setViewportSize({ width, height: 720 })
    await expect(photo).toBeInViewport()
    await expect(chatDots.last()).toBeInViewport()
    expect(await initials.evaluate(element => element.scrollWidth - element.clientWidth)).toBe(0)
    if (width === 390) {
      await composer.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/messenger-typing-peek.png'), animations: 'disabled' })
    }
  }
})

test('shows provider presence on direct contacts and on individual group sender avatars', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 })
  await mount(page, true)
  const conversations = page.getByRole('complementary', { name: 'Conversations' })
  await expect(conversations.getByRole('group', { name: 'Conversation Alice' }).locator('[data-presence-dot="unavailable"]')).toBeVisible()
  await expect(conversations.getByRole('group', { name: 'Conversation Bob' }).locator('[data-presence-dot="offline"]')).toBeVisible()
  const group = conversations.getByRole('group', { name: 'Conversation Project group' })
  await expect(group.locator('[data-presence-dot]')).toHaveCount(0)
  await group.getByRole('button', { name: /^Project group/ }).click()
  await expect(page.locator('[data-message-id="$one"] [data-presence-dot="offline"]')).toBeVisible()
  await expect(page.locator('[data-message-id="$two"]')).toBeVisible()
  await expect(page.locator('[data-message-id="$two"] [data-presence-dot]')).toHaveCount(0)
})
