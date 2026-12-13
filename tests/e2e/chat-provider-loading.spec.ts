import path from 'node:path'
import { expect, test } from '@playwright/test'
import { registerAgentTestUser } from './helpers/agent-user'

const api = process.env.API_URL || 'http://127.0.0.1:8100'

test('locks the provider selector with a spinner until the opened chat provider loads', async ({ page, request }) => {
  test.setTimeout(90_000)
  const desktopViewport = page.viewportSize()!
  await page.setViewportSize({ width: 393, height: 851 })
  await page.emulateMedia({ colorScheme: 'dark', reducedMotion: 'no-preference' })

  const token = await registerAgentTestUser(request, api, `provider-load-${Date.now()}`, 'provider-load-test-password')
  const headers = { Authorization: `Bearer ${token}` }

  const created = await request.post(`${api}/api/sessions`, {
    headers,
    data: { name: 'Saved Codex chat' },
  })
  expect(created.ok()).toBeTruthy()
  const { id: sessionId } = await created.json() as { id: string }

  const saved = await request.patch(`${api}/api/sessions/${sessionId}/state`, {
    headers,
    data: {
      'chat.provider': 'codex-test',
      'chat.cliModels': { 'codex-test': 'gpt-5.4' },
      todo_list: [{ id: 1, title: 'Verify the mobile layout', status: 'completed' }],
    },
  })
  expect(saved.ok()).toBeTruthy()

  await page.context().addCookies([{ name: 'jait_token', value: token, url: api, httpOnly: true, sameSite: 'Lax' }])
  await page.addInitScript(({ gateway, authToken }) => {
    localStorage.setItem('jait-auth-token', authToken)
    localStorage.setItem('jait-gateway-url', gateway)
    localStorage.setItem('jait.viewMode', 'developer')
  }, { gateway: api, authToken: token })

  await page.route(/\/api\/providers(?:\?|$)/, route => route.fulfill({
    json: {
      providers: [
        { id: 'jait', name: 'Jait', available: true, modes: ['supervised', 'full-access'], nodeId: 'gateway' },
        { id: 'codex-test', providerType: 'codex', name: 'Codex test', available: true, modes: ['supervised', 'full-access'], nodeId: 'gateway' },
      ],
      remoteProviders: [],
    },
  }))
  await page.route('**/api/providers/*/models*', route => route.fulfill({
    json: {
      models: [
        { id: 'gpt-5.4', name: 'GPT-5.4', isDefault: true },
        { id: 'gpt-5.4-mini', name: 'GPT-5.4 Mini' },
      ],
    },
  }))

  const replyText = 'The newest reply stays close to the composer.'
  await page.route(`**/api/sessions/${sessionId}/messages*`, route => route.fulfill({ json: {
    messages: [
      { id: 'prompt-1', role: 'user', content: 'How does the chat layout look on mobile?' },
      { id: 'reply-1', role: 'assistant', content: `## Layout check\n\n${replyText}` },
    ],
    total: 2,
    streaming: false,
    seq: 0,
  } }))

  // Hold the chat's saved state (WS full-state + REST state fetch) until we
  // inspect the loading spinner and verify selection is blocked.
  let holdStateFetch = true
  let holdFullState = true
  let pendingFullStateSend: (() => void) | null = null
  let resolveStateFetch!: () => void
  const stateFetchGate = new Promise<void>((resolve) => { resolveStateFetch = resolve })

  await page.route(`**/api/sessions/${sessionId}/state*`, async (route) => {
    if (route.request().method() === 'GET' && holdStateFetch) {
      await stateFetchGate
    }
    await route.continue()
  })

  await page.routeWebSocket(url => url.host === new URL(api).host && ['/', '/ws'].includes(url.pathname), socket => {
    const server = socket.connectToServer()
    server.onMessage(message => {
      const raw = String(message)
      let event: { type?: string; sessionId?: string } | null = null
      try {
        event = JSON.parse(raw)
      } catch {
        // pass through non-JSON frames unchanged
      }
      if (holdFullState && event?.type === 'ui.full-state' && event.sessionId === sessionId) {
        pendingFullStateSend = () => socket.send(raw)
        return
      }
      socket.send(message)
    })
  })

  let transcriptRequested = false
  let releaseTranscript!: () => void
  const transcriptGate = new Promise<void>(resolve => { releaseTranscript = resolve })
  await page.route(/\/developer-chat-transcript[.-]/, async route => {
    transcriptRequested = true
    await transcriptGate
    await route.continue()
  })

  await page.goto(`/chat?sessionId=${sessionId}`)

  await expect.poll(() => transcriptRequested, { timeout: 40_000 }).toBe(true)
  const moduleLoading = page.getByRole('status').filter({ hasText: /^Loading chat…$/ })
  await expect(moduleLoading).toBeVisible({ timeout: 15_000 })
  await expect(moduleLoading.locator('.loading-indicator > span').first()).toHaveCSS('animation-name', 'loading-indicator-pulse')
  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/chat-transcript-loading.png') })
  const startupDock = page.locator('[data-chat-composer-dock]')
  await expect(startupDock).toBeVisible()
  const mobileNav = page.getByRole('navigation', { name: 'Mobile navigation' })
  await expect(mobileNav).toBeVisible()
  const { y, height } = (await startupDock.boundingBox())!
  const startupBottom = y + height
  expect(Math.abs((await mobileNav.boundingBox())!.y - startupBottom)).toBeLessThanOrEqual(1)
  releaseTranscript()
  await expect(moduleLoading).toBeHidden()

  const loadingButton = page.getByRole('button', { name: 'Loading provider', exact: true })
  await expect(loadingButton).toBeVisible({ timeout: 15_000 })
  await expect(loadingButton).toBeDisabled()
  await expect(loadingButton).toHaveAttribute('aria-busy', 'true')
  await expect(loadingButton.locator('.loading-indicator')).toBeVisible()

  // The stale default provider must not be shown or selectable while loading.
  await expect(page.getByRole('button', { name: /^Provider / })).toHaveCount(0)
  await expect(page.getByRole('listbox', { name: 'Providers' })).toHaveCount(0)

  // Wait for the held full-state packet to be buffered so the screenshot shows
  // the real composer with the spinner in place of the provider selector.
  await expect.poll(() => Boolean(pendingFullStateSend)).toBe(true)
  const latestReply = page.getByText(replyText, { exact: true })
  await expect(latestReply).toBeAttached()
  // Hold the task card past the transcript's ordinary layout deadline. The
  // first visible frame should already include room for the saved card.
  await page.waitForTimeout(2200)
  await expect(latestReply).toBeHidden()
  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/chat-provider-loading-spinner.png') })

  // Session REST state alone is enough to enable and populate the picker.
  holdStateFetch = false
  resolveStateFetch()

  const loadedProvider = page.getByRole('button', { name: /^Provider Codex test, model GPT-5\.4/ })
  await expect(loadedProvider).toBeVisible({ timeout: 15_000 })
  await expect(loadedProvider).toBeEnabled()
  await expect(loadingButton).toHaveCount(0)

  const picker = page.getByRole('listbox', { name: 'Providers' })
  await loadedProvider.click()
  await picker.getByRole('option', { name: 'Jait', exact: true }).click({ timeout: 5_000 })
  await page.getByRole('button', { name: 'Close', exact: true }).click()
  const jaitProvider = page.getByRole('button', { name: /^Provider Jait,/ })
  await expect(jaitProvider).toBeVisible()

  // The earlier WS snapshot still contains Codex. The local edit must win.
  holdFullState = false
  pendingFullStateSend?.()
  pendingFullStateSend = null
  const dock = page.locator('[data-chat-composer-dock]')
  await expect(dock.getByText('All tasks completed')).toBeVisible()
  await expect(jaitProvider).toBeVisible()
  await jaitProvider.click()
  await picker.getByRole('option', { name: /Codex test$/ }).click({ timeout: 5_000 })
  await page.getByRole('button', { name: 'Close', exact: true }).click()
  await expect(loadedProvider).toBeVisible()
  await expect(latestReply).toBeVisible()
  const positions = await latestReply.evaluate(async (reply) => {
    const row = reply.closest('[data-conv-key]')!
    const dock = document.querySelector('[data-chat-composer-dock]')!
    // The composer column starts above the saved-task card and prompt input.
    const composer = dock.firstElementChild!
    const text = document.createRange()
    text.selectNodeContents(reply)
    const frames = []
    for (let frame = 0; frame < 12; frame++) {
      await new Promise<void>(resolve => requestAnimationFrame(() => resolve()))
      frames.push({
        bottom: row.getBoundingClientRect().bottom,
        dockTop: dock.getBoundingClientRect().top,
        textGap: composer.getBoundingClientRect().top - text.getBoundingClientRect().bottom,
      })
    }
    return frames
  })
  const finalBottom = positions.at(-1)!.bottom
  for (const { bottom, dockTop, textGap } of positions) {
    expect(Math.abs(bottom - finalBottom)).toBeLessThanOrEqual(1)
    expect(dockTop - bottom).toBeGreaterThanOrEqual(0)
    expect(dockTop - bottom).toBeLessThanOrEqual(12)
    expect(textGap).toBeGreaterThan(0)
    expect(textGap).toBeLessThanOrEqual(32)
  }
  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/mobile-chat-reply-spacing.png') })

  const replyRow = page.locator('[data-conv-key]').filter({ has: latestReply })
  await replyRow.getByRole('button', { name: 'Message actions' }).click({ timeout: 5_000 })
  const copyAction = page.getByRole('menuitem', { name: 'Copy message' })
  await expect(copyAction).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(copyAction).toBeHidden()
  await page.setViewportSize(desktopViewport)

  // Verify the selector is now usable and displays the saved provider as selected.
  await loadedProvider.click()
  const providersListbox = page.getByRole('listbox', { name: 'Providers' })
  await expect(providersListbox).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(providersListbox).toHaveCount(0)

  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/chat-provider-loaded.png') })

  // Regression check: leaving to a new draft chat and reopening the same chat
  // in-app must re-subscribe and resolve cleanly (never stuck on the spinner).
  await page.getByRole('button', { name: 'New chat', exact: true }).click()
  await page.getByRole('menuitem', { name: 'Open here', exact: true }).click()
  const draftProvider = page.getByRole('button', { name: /^Provider / })
  await expect(draftProvider).toBeEnabled({ timeout: 10_000 })
  await draftProvider.click()
  await page.getByRole('listbox', { name: 'Providers' }).getByRole('option', { name: 'Jait', exact: true }).click()
  await page.keyboard.press('Escape')

  await page.getByRole('button', { name: 'Projects & Chats', exact: true }).click()
  await page.getByText('Saved Codex chat', { exact: true }).click()
  await expect(loadedProvider).toBeVisible({ timeout: 15_000 })
  await expect(loadedProvider).toBeEnabled()
})
