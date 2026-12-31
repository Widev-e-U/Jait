import { test, expect } from '@playwright/test'
import path from 'node:path'

const shotsDir = path.resolve(__dirname, '../../.jait/shots')

async function openBrowserMenu(page: import('@playwright/test').Page) {
  const menu = page.getByLabel(/^(Browser menu|Browser view settings)$/)
  if (!await menu.evaluate(el => (el.parentElement as HTMLDetailsElement).open)) await menu.click()
}

test('chat browser supports takeover, sign-in interaction, sharing, reload and expired sessions', async ({ page }) => {
  let shared = true
  let expired = false
  let denyShare = false
  const writes: boolean[] = []
  await page.route('**/api/preview/session/chat-fixture', route => route.fulfill({ json: { session: expired ? null : { sessionId: 'chat-fixture', browserId: 'browser-chat-fixture', status: 'ready', url: '/noVNC/vnc_lite.html?path=api/live-view/6080/websockify', sharedWithAgent: shared } } }))
  await page.route('**/api/preview/share', async route => {
    if (denyShare) { await route.fulfill({ status: 403, json: { error: 'denied' } }); return }
    const body = route.request().postDataJSON()
    expect(body.sessionId).toBe('chat-fixture')
    shared = body.sharedWithAgent
    writes.push(shared)
    await route.fulfill({ json: { session: { sharedWithAgent: shared } } })
  })
  await page.route('**/api/preview/access', route => {
    const { source } = route.request().postDataJSON()
    return route.fulfill({ json: { url: source + '&ticket=fixture' } })
  })
  // The VNC transport is isolated here; the real browser card, auth-grant hook,
  // iframe, controller buttons and API flow all run unmocked in the web app.
  await page.route('**/noVNC/vnc_lite.html?**', route => route.fulfill({ contentType: 'text/html', body: '<label>Email<input aria-label="Email"></label><button>Sign in</button><script>window.addEventListener("message", e => { if (e.source === parent && e.data?.type === "jait-vnc-control") document.body.dataset.viewOnly = String(e.data.viewOnly) }); window.parent.postMessage({ type: "jait-vnc-status", status: "connected" }, location.origin)</script>' }))
  await page.goto('/chat-browser-repro.html')
  const frame = page.getByTitle('Agent browser')
  await expect(frame).toBeVisible()
  await expect(frame).toHaveAttribute('src', /view_only=1/)
  await openBrowserMenu(page)
  await page.getByRole('button', { name: /^(Share with agent|Take control)$/ }).click()
  await openBrowserMenu(page)
  await expect(page.getByRole('button', { name: /^(Share with agent|Take control)$/ })).toHaveAttribute('aria-label', 'Share with agent')
  await expect(frame).toHaveAttribute('src', /view_only=1/)
  await expect(page.frameLocator('iframe[title="Agent browser"]').locator('body')).toHaveAttribute('data-view-only', 'false')
  await page.frameLocator('iframe[title="Agent browser"]').getByRole('textbox', { name: 'Email' }).fill('test@example.com')
  await expect(page.frameLocator('iframe[title="Agent browser"]').getByRole('textbox')).toHaveValue('test@example.com')
  await page.reload()
  await expect(page.locator('[data-browser-panel]')).toHaveAttribute('data-browser-minimized', 'true')
  await page.getByRole('button', { name: 'Expand browser', exact: true }).click()
  await openBrowserMenu(page)
  await expect(page.getByRole('button', { name: /^(Share with agent|Take control)$/ })).toHaveAttribute('aria-label', 'Share with agent')
  await expect(frame).toHaveAttribute('src', /view_only=1/)
  denyShare = true
  await openBrowserMenu(page)
  await page.getByRole('button', { name: /^(Share with agent|Take control)$/ }).click()
  await expect(page.getByRole('alert')).toContainText('Could not change browser control')
  await openBrowserMenu(page)
  await expect(page.getByRole('button', { name: /^(Share with agent|Take control)$/ })).toHaveAttribute('aria-label', 'Share with agent')
  denyShare = false
  await openBrowserMenu(page)
  await page.getByRole('button', { name: /^(Share with agent|Take control)$/ }).click()
  await expect(frame).toHaveAttribute('src', /view_only=1/)
  await expect(page.frameLocator('iframe[title="Agent browser"]').locator('body')).toHaveAttribute('data-view-only', 'false')
  expect(writes).toEqual([false, true])
  await page.screenshot({ path: path.join(shotsDir, 'chat-browser-desktop.png'), fullPage: true })
  await page.setViewportSize({ width: 390, height: 844 })
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true)
  await page.screenshot({ path: path.join(shotsDir, 'chat-browser-mobile.png'), fullPage: true })
  await page.getByRole('button', { name: 'Fill workspace' }).click()
  await page.getByRole('button', { name: 'Minimize browser', exact: true }).click()
  await expect(frame).toHaveCount(1)
  await expect(page.getByRole('region', { name: 'Chat browser', exact: true })).toHaveAttribute('data-browser-minimized', 'true')
  expired = true
  await page.evaluate(async () => {
    const source = new URL('/src/lib/gateway-events.ts', location.origin)
    const { publishGatewayEvent }: typeof import('../../apps/web/src/lib/gateway-events') = await import(source.href)
    publishGatewayEvent('preview.session', { session: { sessionId: 'chat-fixture', status: 'stopped' } })
  })
  await page.getByRole('button', { name: 'Expand browser', exact: true }).click()
  await expect(page.getByText('No live browser is available for this chat.')).toBeVisible()
  await expect(frame).toHaveCount(0)
})


test('one sticky browser follows the conversation and minimizes without reconnecting or changing control', async ({ page }) => {
  let grants = 0
  const shares: unknown[] = []
  await page.route('**/api/preview/session/chat-fixture', route => route.fulfill({ json: { session: { sessionId: 'chat-fixture', browserId: 'browser-chat-fixture', status: 'ready', url: '/noVNC/vnc_lite.html?path=api/live-view/6080/websockify', sharedWithAgent: false } } }))
  await page.route('**/api/preview/access', route => {
    grants++
    const { source } = route.request().postDataJSON()
    return route.fulfill({ json: { url: source + '&ticket=fixture' } })
  })
  await page.route('**/api/preview/share', route => { shares.push(route.request().postDataJSON()); return route.fulfill({ json: { session: { sharedWithAgent: true } } }) })
  await page.route('**/noVNC/vnc_lite.html?**', route => route.fulfill({ contentType: 'text/html', body: '<body style="margin:0;background:#def;height:100vh"><h1>Live browser</h1><input aria-label="Draft"><script>window.parent.postMessage({ type: "jait-vnc-status", status: "connected" }, location.origin)</script>' }))
  await page.goto('/chat-browser-repro.html')
  const panel = page.getByRole('region', { name: 'Chat browser', exact: true })
  const frame = page.getByTitle('Agent browser')
  await expect(panel).toHaveAttribute('data-browser-controller', 'user')
  await expect(panel).toHaveAttribute('data-browser-minimized', 'true')
  await panel.getByRole('button', { name: 'Expand browser', exact: true }).click()
  await expect(frame).toBeVisible()
  await openBrowserMenu(page)
  await openBrowserMenu(page)
  await expect(page.getByRole('button', { name: /^(Share with agent|Take control)$/ })).toBeEnabled()
  await page.frameLocator('iframe[title="Agent browser"]').getByRole('textbox', { name: 'Draft' }).fill('Keep this browser session')
  const connectedGrants = grants
  const before = await panel.boundingBox()
  const scroll = page.locator('[data-conversation-scroll]')
  // The panel floats above the transcript rather than taking a row in the
  // column, so the chat is not pushed down: both share the same top edge and
  // the panel overlaps the transcript instead of sitting above it.
  const scrollBox = (await scroll.boundingBox())!
  // The expanded panel is sized from the conversation frame (55% of its height,
  // capped at 480px), so the expectation follows the frame instead of a fixed
  // pixel value that only matched the earlier hard-coded panel size.
  expect(before!.width).toBeGreaterThan(650)
  expect(before!.height).toBeGreaterThan(scrollBox.height * 0.5)
  expect(before!.height).toBeLessThanOrEqual(480)
  expect(scrollBox.y).toBeLessThanOrEqual(before!.y + 1)
  expect(before!.y).toBeLessThan(scrollBox.y + scrollBox.height)
  // The URL, refresh, tools, agent toggle, options and collapse share one header.
  const header = panel.locator('form')
  await expect(header.getByRole('textbox', { name: 'Browser URL' })).toBeVisible()
  await openBrowserMenu(page)
  await expect(header.getByRole('button', { name: 'Refresh', exact: true })).toBeVisible()
  await openBrowserMenu(page)
  await expect(header.getByRole('button', { name: /^(Share with agent|Take control)$/ })).toBeVisible()
  await expect(header.getByRole('button', { name: 'Fill workspace' })).toBeVisible()
  await openBrowserMenu(page)
  await expect(panel.getByRole('button', { name: 'Adjust view', exact: true })).toBeVisible()
  await expect(panel.getByRole('button', { name: 'Reconnect browser' })).toBeVisible()
  await panel.getByRole('button', { name: 'Zoom in', exact: true }).click()
  await expect(panel.getByLabel('View zoom', { exact: true })).toHaveText('120%')
  await panel.getByRole('button', { name: 'Reset view', exact: true }).click()
  await openBrowserMenu(page)
  await page.getByRole('button', { name: 'Another browser action' }).click()
  await page.getByRole('button', { name: 'Another browser action' }).click()
  await expect(panel).toHaveCount(1)
  await expect(frame).toHaveCount(1)
  await scroll.evaluate(element => { element.scrollTop = 0 })
  await expect.poll(async () => Math.abs((await panel.boundingBox())!.y - before!.y)).toBeLessThanOrEqual(1)
  await page.getByRole('button', { name: 'Fill workspace' }).click()
  await page.getByRole('button', { name: 'Minimize browser', exact: true }).click()
  await expect(panel).toHaveAttribute('data-browser-minimized', 'true')
  // The shrink is animated, so the final box has to be awaited, not sampled.
  await expect.poll(async () => Math.round((await panel.boundingBox())!.width)).toBe(160)
  await expect.poll(async () => Math.round((await panel.boundingBox())!.height)).toBe(90)
  expect((await panel.boundingBox())!.y).toBeGreaterThanOrEqual(before!.y + 35)
  await expect(panel.getByRole('button')).toHaveCount(3)
  for (const name of ['Expand browser', 'Windowed browser', 'Fill workspace']) {
    await expect(panel.getByRole('button', { name, exact: true })).toBeVisible()
  }
  await expect(panel.locator('iframe')).toHaveCount(1)
  await expect(frame).toHaveAttribute('src', /view_only=1/)
  expect(shares).toEqual([])
  await page.screenshot({ path: path.join(shotsDir, 'chat-browser-minimized.png') })
  await page.getByRole('button', { name: 'Another browser action' }).click()
  await expect(panel).toHaveAttribute('data-browser-minimized', 'true')
  await panel.getByRole('button', { name: 'Expand browser', exact: true }).focus()
  await page.keyboard.press('Enter')
  await expect(panel).toHaveAttribute('data-browser-minimized', 'false')
  await expect(page.frameLocator('iframe[title="Agent browser"]').getByRole('textbox', { name: 'Draft' })).toHaveValue('Keep this browser session')
  expect(grants).toBe(connectedGrants)
  await page.getByRole('button', { name: 'Switch chat' }).click()
  await expect(panel).toHaveCount(0)
  await expect(frame).toHaveCount(0)
  await page.getByRole('button', { name: 'Switch chat' }).click()
  await expect(panel).toHaveCount(1)
  await expect(frame).toHaveCount(1)
  await page.setViewportSize({ width: 390, height: 844 })
  await expect(panel).toBeVisible()
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true)
})

test('the unified header navigates, refreshes and keeps the same browser through fullscreen', async ({ page }) => {
  let currentUrl = 'https://example.com/login'
  let shared = false
  let reloads = 0
  const session = () => ({ sessionId: 'chat-fixture', browserId: 'browser-chat-fixture', status: 'ready', url: '/noVNC/vnc_lite.html?path=api/live-view/6080/websockify', sharedWithAgent: shared, metrics: { url: currentUrl } })
  await page.route('**/api/preview/session/chat-fixture', route => route.fulfill({ json: { session: session() } }))
  await page.route('**/api/preview/access', route => route.fulfill({ json: { url: route.request().postDataJSON().source + '&ticket=fixture' } }))
  await page.route('**/api/preview/navigate', route => {
    expect(route.request().postDataJSON().sessionId).toBe('chat-fixture')
    currentUrl = route.request().postDataJSON().url
    return route.fulfill({ json: { session: session() } })
  })
  await page.route('**/api/preview/reload', route => { reloads++; return route.fulfill({ json: { session: session() } }) })
  await page.route('**/api/preview/share', route => { shared = route.request().postDataJSON().sharedWithAgent; return route.fulfill({ json: { session: session() } }) })
  await page.route('**/noVNC/vnc_lite.html?**', route => route.fulfill({ contentType: 'text/html', body: '<h1>Example page</h1><script>window.parent.postMessage({type:"jait-vnc-status",status:"connected"},location.origin)</script>' }))
  await page.goto('/chat-browser-repro.html')
  const panel = page.getByRole('region', { name: 'Chat browser', exact: true })
  await expect(panel).toHaveAttribute('data-browser-controller', 'user')
  await expect(panel).toHaveAttribute('data-browser-minimized', 'true')
  await panel.getByRole('button', { name: 'Expand browser', exact: true }).click()
  const url = panel.getByRole('textbox', { name: 'Browser URL' })
  await expect(url).toBeEnabled()
  await url.fill('example.com/docs')
  await url.press('Enter')
  await expect(url).toHaveValue('https://example.com/docs')
  await openBrowserMenu(page)
  await panel.getByRole('button', { name: 'Refresh', exact: true }).click()
  await expect.poll(() => reloads).toBe(1)
  await page.frameLocator('iframe[title="Agent browser"]').locator('html').evaluate(el => el.setAttribute('data-session-marker', 'same-session'))
  await openBrowserMenu(page)
  await panel.getByRole('button', { name: 'Enter fullscreen' }).click()
  await expect.poll(() => page.evaluate(() => document.fullscreenElement?.hasAttribute('data-browser-panel'))).toBe(true)
  await expect(url).toBeVisible()
  await openBrowserMenu(page)
  await expect(panel.getByRole('button', { name: /^(Share with agent|Take control)$/ })).toBeVisible()
  await expect(page.frameLocator('iframe[title="Agent browser"]').locator('html')).toHaveAttribute('data-session-marker', 'same-session')
  await panel.getByRole('button', { name: 'Exit fullscreen' }).click()
  await openBrowserMenu(page)
  await panel.getByRole('button', { name: /^(Share with agent|Take control)$/ }).click()
  await openBrowserMenu(page)
  await openBrowserMenu(page)
  await expect(panel.getByRole('button', { name: /^(Share with agent|Take control)$/ })).toHaveAttribute('aria-label', 'Take control')
  await expect(url).toBeEditable()
  await expect(panel.getByRole('button', { name: 'Refresh', exact: true })).toBeEnabled()
  await url.fill('example.com/shared')
  await url.press('Enter')
  await expect(url).toHaveValue('https://example.com/shared')
  await openBrowserMenu(page)
  await panel.getByRole('button', { name: 'Refresh', exact: true }).click()
  await expect.poll(() => reloads).toBe(2)
  expect(shared).toBe(true)
  await panel.getByRole('button', { name: 'Fill workspace' }).click()
  await panel.getByRole('button', { name: 'Minimize browser' }).click()
  await panel.getByRole('button', { name: 'Expand browser' }).click()
  await openBrowserMenu(page)
  await openBrowserMenu(page)
  await expect(panel.getByRole('button', { name: /^(Share with agent|Take control)$/ })).toHaveAttribute('aria-label', 'Take control')
})

test.describe('live browser discovery in chat', () => {
  const sessionId = 'chat-fixture'
  const browserId = 'preview-839046221'
  const address = 'https://example.test/guide'
  const session = {
    sessionId, browserId, status: 'ready', sharedWithAgent: true, publicBrowser: true,
    url: '/noVNC/vnc_lite.html?path=api/live-view/839046221/websockify', metrics: { url: address },
  }

  test.use({ viewport: { width: 390, height: 844 }, hasTouch: true })

  test('an unavailable browser check stays in the transcript without covering it', async ({ page }) => {
    await page.addInitScript(() => {
      Reflect.set(window, '__chatBrowserFixture', {
        sessionId: 'chat-fixture', messageCount: 0,
        call: {
          callId: 'probe', tool: 'browser.check', args: { selector: 'form' }, status: 'success', startedAt: 1,
          result: { ok: true, message: 'Completed', data: { available: false, message: 'A shared, non-secret preview is required for this session.' } },
        },
      })
    })
    await page.route('**/api/preview/session/*', route => route.fulfill({ json: { session: null } }))
    await page.goto('/chat-browser-repro.html?mobile-header')
    const group = page.getByRole('button', { name: /1 browser tool call/ })
    await expect(group).toBeVisible()
    await expect(page.locator('[data-browser-panel]')).toHaveCount(0)
    await expect(group).toContainText('1 failed')
    if (await group.getAttribute('aria-expanded') === 'false') await group.click()
    await expect(page.getByText(/Browser Check failed/i)).toBeVisible()
  })

  test('an empty lookup leaves the transcript clear until a live viewer is available', async ({ page }) => {
    await page.addInitScript(() => {
      Reflect.set(window, '__chatBrowserFixture', {
        sessionId: 'chat-fixture', messageCount: 0,
        call: { callId: 'check', tool: 'browser.check', args: {}, status: 'success', startedAt: 1,
          result: { ok: true, message: 'Checked', data: { matched: true } } },
      })
    })
    await page.route('**/api/preview/session/chat-fixture', route => route.fulfill({ json: { session: null } }))
    await page.route('**/api/preview/access', route => route.fulfill({ json: { url: route.request().postDataJSON().source } }))
    await page.route('**/noVNC/vnc_lite.html?**', route => route.fulfill({
      contentType: 'text/html',
      body: '<h1>Ready now</h1><script>parent.postMessage({type:"jait-vnc-status",status:"connected"},location.origin)</script>',
    }))
    const initial = page.waitForResponse('**/api/preview/session/chat-fixture')
    await page.goto('/chat-browser-repro.html?mobile-header')
    await (await initial).finished()
    await expect(page.locator('[data-browser-panel]')).toHaveCount(0)
    await page.evaluate(async session => {
      const source = new URL('/src/lib/gateway-events.ts', location.origin)
      const { publishGatewayEvent }: typeof import('../../apps/web/src/lib/gateway-events') = await import(source.href)
      publishGatewayEvent('preview.session', { session }, session.sessionId)
    }, session)
    const panel = page.getByLabel('Chat browser', { exact: true })
    await expect(panel.getByTitle('Agent browser')).toBeVisible()
    await expect(panel).toHaveAttribute('data-browser-minimized', 'false')
    await expect.poll(async () => (await panel.boundingBox())!.width).toBeLessThan(390)
    await expect.poll(async () => (await panel.boundingBox())!.y).toBeGreaterThanOrEqual(56)
  })

  for (const first of ['running call', 'ready event'] as const) {
    test(`one public viewer appears when the ${first} arrives first`, async ({ page }) => {
      await page.addInitScript(({ first, sessionId, browserId, address }) => {
        Reflect.set(window, '__chatBrowserFixture', {
          sessionId, messageCount: 0, initiallyUnused: first === 'ready event', initiallyRunning: first === 'running call',
          call: {
            callId: 'open', tool: 'mcp__jait_core__browser_open', args: { url: address },
            status: 'success', startedAt: 1, completedAt: 2,
            result: { ok: true, message: 'Opened', data: {
              browserId, documentUrl: address, title: 'Project guide',
              browserSession: { sessionId, browserId, controller: 'agent', publicBrowser: true, status: 'ready' },
            } },
          },
        })
      }, { first, sessionId, browserId, address })

      let ready = first === 'ready event'
      let grants = 0
      await page.route('**/api/preview/session/chat-fixture', route => route.fulfill({ json: { session: ready ? session : null } }))
      await page.route('**/api/preview/access', route => {
        grants++
        const source = new URL(route.request().postDataJSON().source)
        expect(source.searchParams.get('path')).toBe('api/live-view/839046221/websockify')
        source.searchParams.set('path', 'preview/fixture/live/839046221/websockify')
        return route.fulfill({ json: { url: source.href } })
      })
      await page.route('**/noVNC/vnc_lite.html?**', route => route.fulfill({
        contentType: 'text/html',
        body: '<h1>Project guide</h1><input aria-label="Note"><script>parent.postMessage({type:"jait-vnc-status",status:"connected"},location.origin)</script>',
      }))
      const panel = page.getByRole('region', { name: 'Chat browser', exact: true })
      const frame = page.frameLocator('iframe[title="Agent browser"]')
      if (first === 'running call') {
        const initialRead = page.waitForResponse('**/api/preview/session/chat-fixture')
        await page.goto('/chat-browser-repro.html')
        await (await initialRead).finished()
        ready = true
        // No socket event. Only the result on the original tool call announces readiness.
        await page.getByRole('button', { name: 'Finish browser action' }).click()
      } else {
        await page.goto('/chat-browser-repro.html')
        await expect(page.getByRole('button', { name: 'Open browser' })).toBeVisible()
        const publish = (id: string, owner = id) => page.evaluate(async ({ session, owner }) => {
          const source = new URL('/src/lib/gateway-events.ts', location.origin)
          const { publishGatewayEvent }: typeof import('../../apps/web/src/lib/gateway-events') = await import(source.href)
          publishGatewayEvent('preview.session', { session }, owner)
        }, { session: { ...session, sessionId: id }, owner })
        await publish('different-chat')
        await publish(sessionId, 'different-chat')
        await publish('different-chat', sessionId)
        await expect(panel).toHaveCount(0)
        await publish(sessionId)
      }
      await expect(frame.getByRole('heading', { name: 'Project guide' })).toBeVisible()
      await expect(panel).toHaveAttribute('data-browser-minimized', 'false')
      await expect(panel.getByLabel('Browser URL')).toHaveValue(address)
      const note = frame.getByRole('textbox', { name: 'Note' })
      await note.fill('Keep this page')
      await page.getByRole('button', { name: first === 'ready event' ? 'Open browser' : 'Another browser action' }).click()
      await expect(page.getByLabel('Browser activity').first()).toBeVisible()
      await expect(note).toHaveValue('Keep this page')
      await expect(panel.locator('iframe')).toHaveCount(1)
      expect(grants).toBe(1)
    })
  }
})

test('the Rust public browser uses the chat grant and never offers project recovery', async ({ page }) => {
  const sessionId = 'public-chat'
  const browserId = 'preview-839046221'
  const pageUrl = 'https://public.example.test/guide'
  const viewer = '/noVNC/vnc_lite.html?path=api/live-view/839046221/websockify'
  await page.addInitScript(({ sessionId, browserId, pageUrl }) => {
    Reflect.set(window, '__chatBrowserFixture', {
      sessionId, messageCount: 0,
      call: {
        callId: 'approved', tool: 'mcp__jait_core__browser_open', args: { url: pageUrl },
        status: 'success', startedAt: 1, completedAt: 2,
        result: { ok: true, message: 'Opened', data: {
          browserId, documentUrl: pageUrl, title: 'Fixture page',
          browserSession: { sessionId, browserId, controller: 'agent', publicBrowser: true, status: 'ready' },
        } },
      },
    })
  }, { sessionId, browserId, pageUrl })

  let reads = 0
  let grants = 0
  let stopped = false
  let restarts = 0
  let release!: () => void
  const pending = new Promise<void>(resolve => { release = resolve })
  await page.route('**/api/preview/session/public-chat', async route => {
    reads++
    await pending
    await route.fulfill({ json: { session: {
      sessionId, browserId, publicBrowser: true, sharedWithAgent: true, origin: 'agent',
      status: stopped ? 'stopped' : 'ready', target: stopped ? pageUrl : null,
      url: stopped ? null : viewer, metrics: { url: pageUrl },
    } } })
  })
  await page.route('**/api/preview/access', route => {
    grants++
    const source = new URL(route.request().postDataJSON().source)
    expect(source.searchParams.get('path')).toBe('api/live-view/839046221/websockify')
    expect(source.searchParams.get('view_only')).toBe('1')
    source.searchParams.set('path', 'preview/fixture/live/839046221/websockify')
    return route.fulfill({ json: { url: source.href } })
  })
  await page.route(/\/api\/preview\/(?:restart|reopen)$/, route => {
    restarts++
    return route.fulfill({ status: 403, json: { error: 'Unexpected project recovery' } })
  })
  await page.route('**/noVNC/vnc_lite.html?**', route => route.fulfill({
    contentType: 'text/html',
    body: '<body>Fixture viewer<script>parent.postMessage({type:"jait-vnc-status",status:"connected"},location.origin)</script></body>',
  }))
  await page.goto('/chat-browser-repro.html')
  const panel = page.getByLabel('Chat browser', { exact: true })
  try {
    await expect(panel.getByText('Connecting to browser…')).toBeVisible()
    await expect(panel.locator('iframe')).toHaveCount(0)
    await expect(panel.getByText('No live browser is available for this chat.')).toHaveCount(0)
  } finally { release() }
  await expect(panel.getByTitle('Agent browser')).toHaveAttribute('src', /preview%2Ffixture%2Flive%2F839046221/)
  await expect(panel.getByLabel('Browser URL')).toHaveValue(pageUrl)
  await expect(page.getByLabel('Browser activity')).toContainText('Fixture page')
  expect(reads).toBe(1)
  expect(grants).toBe(1)
  for (const width of [1100, 390]) {
    await page.setViewportSize({ width, height: 800 })
    await openBrowserMenu(page)
    await expect(panel.getByRole('button', { name: 'Take control' })).toBeVisible()
    await expect(panel.getByRole('button', { name: 'Browser tools' })).toHaveCount(0)
    await expect(panel.getByRole('button', { name: 'Restart browser' })).toHaveCount(0)
  }
  expect(await page.evaluate(id => localStorage.getItem('jait:browser-last-url:' + id), sessionId)).toBeNull()

  stopped = true
  await page.reload()
  await expect(panel.getByText('No live browser is available for this chat.')).toBeVisible()
  await expect(panel.getByRole('button', { name: 'Reload last page' })).toHaveCount(0)
  await expect(panel.locator('iframe')).toHaveCount(0)
  expect(restarts).toBe(0)
  expect(grants).toBe(1)
})

test('a later owner handoff wins over delayed sharing and another browser’s history', async ({ page }) => {
  await page.setViewportSize({ width: 1100, height: 800 })
  const sessionId = 'chat-fixture'
  const session = {
    sessionId, browserId: 'preview-839046221', status: 'ready', publicBrowser: true,
    url: '/noVNC/vnc_lite.html?path=api/live-view/839046221/websockify',
    sharedWithAgent: true, metrics: { url: 'https://public.example.test/start' },
  }
  let release!: () => void
  const pending = new Promise<void>(resolve => { release = resolve })
  await page.route('**/api/preview/session/chat-fixture', route => route.fulfill({ json: { session } }))
  await page.route('**/api/preview/access', route => route.fulfill({ json: { url: route.request().postDataJSON().source } }))
  await page.route('**/noVNC/vnc_lite.html?**', route => route.fulfill({
    contentType: 'text/html',
    body: '<body>Viewer<script>parent.postMessage({type:"jait-vnc-status",status:"connected"},location.origin)</script></body>',
  }))
  await page.route('**/api/preview/share', async route => {
    const { sharedWithAgent } = route.request().postDataJSON()
    const reply = { ...session, sharedWithAgent }
    if (sharedWithAgent) await pending
    else session.sharedWithAgent = false
    await route.fulfill({ json: { session: reply } })
  })
  await page.route('**/api/preview/history', route => route.fulfill({ json: {
    session: { ...session, browserId: 'preview-539042111', metrics: { url: 'https://previous.example.test/' } },
  } }))
  await page.goto('/chat-browser-repro.html')
  const panel = page.getByLabel('Chat browser', { exact: true })
  const address = panel.getByLabel('Browser URL')
  await expect(address).toHaveValue(session.metrics.url)
  await panel.getByRole('button', { name: 'Take control' }).click()
  const share = panel.getByRole('button', { name: 'Share with agent' })
  try {
    await share.click()
    await expect(share).toBeDisabled()
    session.metrics = { url: 'https://public.example.test/owner' }
    await page.evaluate(sessionId => window.dispatchEvent(new CustomEvent('jait-browser-handoff', {
      detail: { sessionId, pending: true },
    })), sessionId)
    await expect(address).toHaveValue(session.metrics.url)
  } finally { release() }
  await expect(share).toBeEnabled()
  await expect(panel).toHaveAttribute('data-browser-controller', 'user')
  await panel.getByRole('button', { name: 'Back', exact: true }).click()
  await expect(panel.getByText('Browser session unavailable.')).toBeVisible()
  await expect(address).toHaveValue(session.metrics.url)
})

test('a late project restart cannot replace the owner’s newer public browser', async ({ page }) => {
  await page.setViewportSize({ width: 1100, height: 800 })
  const original = {
    sessionId: 'chat-fixture', browserId: 'preview-6080', status: 'ready', sharedWithAgent: true,
    url: '/noVNC/vnc_lite.html?path=api/live-view/6080/websockify',
    metrics: { url: 'http://localhost:3000/project' },
  }
  const replacement = {
    ...original, browserId: 'preview-839046221', publicBrowser: true, sharedWithAgent: false,
    url: '/noVNC/vnc_lite.html?path=api/live-view/839046221/websockify',
    metrics: { url: 'https://public.example.test/owner' },
  }
  let release!: () => void
  const pending = new Promise<void>(resolve => { release = resolve })
  await page.route('**/api/preview/session/chat-fixture', route => route.fulfill({ json: { session: original } }))
  await page.route('**/api/preview/access', route => route.fulfill({ json: { url: route.request().postDataJSON().source } }))
  await page.route('**/noVNC/vnc_lite.html?**', route => route.fulfill({
    contentType: 'text/html',
    body: '<body>Viewer<script>parent.postMessage({type:"jait-vnc-status",status:"connected"},location.origin)</script></body>',
  }))
  await page.route('**/api/preview/restart', async route => {
    await pending
    await route.fulfill({ json: { session: original } })
  })
  await page.goto('/chat-browser-repro.html')
  const panel = page.getByLabel('Chat browser', { exact: true })
  const address = panel.getByLabel('Browser URL')
  await expect(address).toHaveValue(original.metrics.url)
  try {
    await openBrowserMenu(page)
    const restarting = page.waitForRequest('**/api/preview/restart')
    await panel.getByRole('button', { name: 'Restart browser' }).click()
    await restarting
    await page.evaluate(async session => {
      const source = new URL('/src/lib/gateway-events.ts', location.origin)
      const { publishGatewayEvent }: typeof import('../../apps/web/src/lib/gateway-events') = await import(source.href)
      publishGatewayEvent('preview.session', { session })
    }, replacement)
    await expect(address).toHaveValue(replacement.metrics.url)
    await expect(panel).toHaveAttribute('data-browser-controller', 'user')
  } finally { release() }
  // The control becomes enabled only after the restart request has settled.
  await expect(panel.getByRole('button', { name: 'Share with agent', exact: true }).first()).toBeEnabled()
  await expect(panel).toHaveAttribute('data-browser-controller', 'user')
  await expect(address).toHaveValue(replacement.metrics.url)
  await expect(panel.getByTitle('Agent browser')).toHaveAttribute('src', /839046221/)
})

test('the first browser tool opens the large panel automatically', async ({ page }) => {
  await page.addInitScript(() => Reflect.set(window, '__chatBrowserFixture', { initiallyUnused: true }))
  await page.route('**/api/preview/session/chat-fixture', route => route.fulfill({ json: { session: { status: 'ready', url: '/noVNC/vnc_lite.html?path=api/live-view/6080/websockify', sharedWithAgent: true } } }))
  await page.route('**/api/preview/access', route => route.fulfill({ json: { url: route.request().postDataJSON().source } }))
  await page.route('**/noVNC/vnc_lite.html?**', route => route.fulfill({ contentType: 'text/html', body: '<h1>Example page</h1>' }))
  await page.goto('/chat-browser-repro.html')
  const panel = page.getByRole('region', { name: 'Chat browser', exact: true })
  await expect(panel).toHaveCount(0)
  await page.getByRole('button', { name: 'Open browser', exact: true }).click()
  await expect(panel).toHaveAttribute('data-browser-minimized', 'false')
  await expect.poll(async () => Math.round((await panel.boundingBox())!.width)).toBeGreaterThan(650)
  await expect(page.getByTitle('Agent browser')).toHaveCount(1)
})

test('browser window moves and resizes within chat and restores after filling the panel', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 })
  await page.route('**/api/preview/session/chat-fixture', route => route.fulfill({ json: { session: { status: 'ready', url: '/noVNC/vnc_lite.html?path=api/live-view/6080/websockify', sharedWithAgent: true } } }))
  await page.route('**/api/preview/access', route => route.fulfill({ json: { url: route.request().postDataJSON().source } }))
  await page.route('**/noVNC/vnc_lite.html?**', route => route.fulfill({ contentType: 'text/html', body: '<h1>Browser window</h1>' }))
  await page.goto('/chat-browser-repro.html')
  const panel = page.getByRole('region', { name: 'Chat browser', exact: true })
  await expect(panel).toHaveAttribute('data-browser-controller', 'agent')
  await expect(page.getByTitle('Agent browser')).toBeVisible()
  await page.frameLocator('iframe[title="Agent browser"]').locator('html').evaluate(el => el.setAttribute('data-window-marker', 'same-browser'))
  await panel.evaluate(async el => { await Promise.all(el.getAnimations().map(animation => animation.finished)) })
  const initial = (await panel.boundingBox())!
  const resize = (await panel.locator('[data-browser-resize="se"]').boundingBox())!
  await page.mouse.move(resize.x + 4, resize.y + 4)
  await page.mouse.down()
  await page.mouse.move(resize.x - 156, resize.y - 66, { steps: 8 })
  await page.mouse.up()
  await expect.poll(async () => Math.abs((await panel.boundingBox())!.width - (initial.width - 160))).toBeLessThan(2)
  const smaller = (await panel.boundingBox())!
  const handle = (await panel.getByRole('button', { name: 'Move browser', exact: true }).boundingBox())!
  await page.mouse.move(handle.x + 8, handle.y + handle.height / 2)
  await page.mouse.down()
  await page.mouse.move(handle.x + 68, handle.y + handle.height / 2 + 50, { steps: 8 })
  await page.mouse.up()
  await expect.poll(async () => Math.abs((await panel.boundingBox())!.x - (smaller.x + 60))).toBeLessThan(2)
  const moved = (await panel.boundingBox())!
  await panel.getByRole('button', { name: 'Fill workspace', exact: true }).click()
  await expect(panel).toHaveAttribute('data-browser-maximized', 'true')
  const parent = await panel.evaluate(el => {
    if (!(el instanceof HTMLElement) || !el.offsetParent) throw new Error('Browser panel has no layout parent')
    const p = el.offsetParent
    const b = p.getBoundingClientRect()
    return { width: p.clientWidth, height: p.clientHeight, x: b.x, y: b.y }
  })
  await expect.poll(async () => Math.round((await panel.boundingBox())!.height)).toBe(parent.height)
  const filled = (await panel.boundingBox())!
  expect(filled.width).toBe(parent.width)
  expect(filled.x).toBe(parent.x)
  expect(filled.y).toBe(parent.y)
  await panel.getByRole('button', { name: 'Minimize browser', exact: true }).click()
  await panel.getByRole('button', { name: 'Expand browser', exact: true }).click()
  await expect.poll(async () => Math.round((await panel.boundingBox())!.width)).toBe(Math.round(moved.width))
  expect(Math.round((await panel.boundingBox())!.x)).toBe(Math.round(moved.x))
  await expect(page.frameLocator('iframe[title="Agent browser"]').locator('html')).toHaveAttribute('data-window-marker', 'same-browser')
  const border = panel.locator('[data-browser-border]')
  await expect(border).toHaveCSS('border-bottom-width', '2px')
  await expect(border).toHaveCSS('pointer-events', 'none')
  const toolbarLayer = panel.locator('[data-browser-toolbar]').locator('xpath=../../..')
  await expect(toolbarLayer).toHaveCSS('z-index', '60')
  await expect(panel.locator('[data-browser-layout]')).toHaveCSS('border-top-left-radius', '12px')
  await openBrowserMenu(page)
  await expect(panel.getByRole('button', { name: 'Restart browser' })).toBeVisible()
  await page.screenshot({ path: path.resolve(shotsDir, 'chat-browser-window.png') })
  await panel.getByRole('button', { name: 'Fill workspace', exact: true }).click()
  await page.keyboard.press('Escape')
  await expect(panel).toHaveAttribute('data-browser-maximized', 'false')
})


test('browser moves over panels while leaving the left sidebar accessible', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 })
  await page.route('**/api/preview/session/chat-fixture', route => route.fulfill({ json: { session: { status: 'ready', url: '/noVNC/vnc_lite.html?path=api/live-view/6080/websockify', sharedWithAgent: true } } }))
  await page.route('**/api/preview/access', route => route.fulfill({ json: { url: route.request().postDataJSON().source } }))
  await page.route('**/noVNC/vnc_lite.html?**', route => route.fulfill({ contentType: 'text/html', body: '<h1>Browser window</h1>' }))
  await page.goto('/chat-browser-repro.html?workspace')
  const panel = page.getByRole('region', { name: 'Chat browser', exact: true })
  await expect(page.getByTitle('Agent browser')).toBeVisible()
  await expect(panel.locator('xpath=..')).toHaveAttribute('data-browser-workspace-overlay', 'true')
  await expect(panel.locator('xpath=..')).toHaveCSS('z-index', '60')
  await panel.evaluate(async el => { await Promise.all(el.getAnimations().map(animation => animation.finished)) })
  const handle = panel.getByRole('button', { name: 'Move browser', exact: true })
  const sidebar = (await page.getByTestId('fixture-sidebar').boundingBox())!
  const project = (await page.getByTestId('fixture-project').boundingBox())!
  const composer = (await page.getByRole('textbox', { name: 'Chat draft' }).boundingBox())!
  const initial = (await panel.boundingBox())!
  const grip = (await handle.boundingBox())!
  await page.mouse.move(grip.x + 8, grip.y + grip.height / 2)
  await page.mouse.down()
  await page.mouse.move(grip.x + 8 + sidebar.x + 20 - initial.x, grip.y + grip.height / 2 + composer.y + composer.height - 20 - (initial.y + initial.height), { steps: 10 })
  await page.mouse.up()
  await expect.poll(async () => (await panel.boundingBox())!.y + (await panel.boundingBox())!.height).toBeGreaterThan(composer.y)
  const moved = (await panel.boundingBox())!
  expect(moved.x).toBeGreaterThanOrEqual(sidebar.x + sidebar.width)
  expect(await page.evaluate(({ x, y }) => document.elementFromPoint(x, y)?.closest('[data-browser-panel]') !== null, { x: sidebar.x + 30, y: moved.y + 30 })).toBe(false)
  expect(await page.evaluate(({ x, y }) => document.elementFromPoint(x, y)?.closest('[data-browser-panel]') !== null, { x: project.x + 30, y: moved.y + 30 })).toBe(true)
  await panel.getByRole('button', { name: 'Fill workspace' }).click()
  await expect.poll(async () => Math.round((await panel.boundingBox())!.x)).toBe(Math.round(sidebar.x + sidebar.width))
  await expect(panel).toHaveCSS('border-radius', '0px')
  await expect(panel.getByRole('button', { name: 'Move browser', exact: true })).toHaveCount(0)
  await expect(panel.getByTitle('Agent browser')).toHaveCSS('border-radius', '0px')
  await expect(panel.getByRole('button', { name: 'Minimize browser', exact: true }).locator('svg')).toHaveClass(/lucide-picture-in-picture-2.*rotate-180/)
  await page.screenshot({ path: path.join(shotsDir, 'chat-browser-workspace.png') })
  const onTop = await page.evaluate(({ x, y }) => document.elementFromPoint(x, y)?.closest('[data-browser-panel]') !== null, {
    x: project.x + 10, y: project.y + 50,
  })
  expect(onTop).toBe(true)
  expect(await page.evaluate(({ x, y }) => document.elementFromPoint(x, y)?.closest('[data-testid="fixture-sidebar"]') !== null, { x: sidebar.x + 10, y: sidebar.y + 40 })).toBe(true)
})

test('returning to a chat recovers its idle browser and control state', async ({ page }) => {
  await page.setViewportSize({ width: 1400, height: 900 })
  let grants = 0
  let stopped = true
  let restarts = 0
  const live = { sessionId: 'chat-fixture', browserId: 'browser-chat-fixture', status: 'ready', origin: 'agent', target: 'https://example.com/page', url: '/noVNC/vnc_lite.html?path=api/live-view/6080/websockify', sharedWithAgent: false }
  await page.route('**/api/preview/session/chat-fixture', route => route.fulfill({ json: { session: stopped ? { ...live, status: 'stopped', url: null } : live } }))
  await page.route('**/api/preview/restart', route => { restarts++; stopped = false; return route.fulfill({ json: { session: live } }) })
  await page.route('**/api/preview/access', route => {
    grants++
    return route.fulfill({ json: { url: route.request().postDataJSON().source } })
  })
  await page.route('**/noVNC/vnc_lite.html?**', route => route.fulfill({ contentType: 'text/html', body: '<script>parent.postMessage({type:"jait-vnc-status",status:"connected"}, location.origin)</script>' }))
  await page.goto('/chat-browser-repro.html?workspace')
  await expect(page.locator('[data-browser-panel]')).toHaveAttribute('data-browser-controller', 'user')
  await expect(page.locator('[data-browser-panel]')).toHaveAttribute('data-browser-minimized', 'true')
  await page.getByRole('button', { name: 'Expand browser', exact: true }).click()
  await expect(page.getByTitle('Agent browser')).toBeVisible()
  await openBrowserMenu(page)
  await expect(page.getByRole('button', { name: 'Share with agent' })).toBeVisible()
  expect(restarts).toBe(1)
  // The desktop viewer floats over the fixture shortcuts at the top of the chat.
  await page.getByRole('button', { name: 'Send user message' }).press('Enter')
  await expect(page.getByTitle('Agent browser')).toHaveCount(0)
  await page.getByRole('button', { name: 'Switch chat' }).click()
  await expect(page.getByTitle('Agent browser')).toHaveCount(0)
  const beforeReturn = grants
  expect(beforeReturn).toBe(1)
  await page.getByRole('button', { name: 'Switch chat' }).click()
  await expect(page.getByTitle('Agent browser')).toBeVisible()
  await expect(page.locator('[data-browser-panel]')).toHaveAttribute('data-browser-controller', 'user')
  expect(grants).toBe(beforeReturn + 1)
  expect(restarts).toBe(1)

  // History may reattach a live browser, but must never restart a stopped one.
  await page.getByRole('button', { name: 'Switch chat' }).press('Enter')
  stopped = true
  const lookup = page.waitForResponse('**/api/preview/session/chat-fixture')
  await page.getByRole('button', { name: 'Switch chat' }).click()
  await (await lookup).finished()
  await expect(page.locator('[data-browser-panel]')).toHaveCount(0)
  expect(restarts).toBe(1)
  expect(grants).toBe(beforeReturn + 1)
})


test('chat entry uses live control and respects a manually minimized browser', async ({ page }) => {
  let sharedWithAgent = false
  await page.route('**/api/preview/session/chat-fixture', route => route.fulfill({ json: { session: {
    status: 'ready', sharedWithAgent, url: '/noVNC/vnc_lite.html?path=api/live-view/6080/websockify',
  } } }))
  await page.route('**/api/preview/access', route => route.fulfill({ json: { url: route.request().postDataJSON().source } }))
  await page.route('**/noVNC/vnc_lite.html?**', route => route.fulfill({ contentType: 'text/html', body: '<h1>Live browser</h1>' }))
  await page.goto('/chat-browser-repro.html')
  const panel = page.locator('[data-browser-panel]')
  // Historical tool metadata says agent, but the live session belongs to the user.
  await expect(panel).toHaveAttribute('data-browser-controller', 'user')
  await expect(panel).toHaveAttribute('data-browser-minimized', 'true')
  await page.getByRole('button', { name: 'Switch chat' }).click()
  await expect(panel).toHaveCount(0)
  sharedWithAgent = true
  await page.getByRole('button', { name: 'Switch chat' }).click()
  await expect(panel).toHaveAttribute('data-browser-controller', 'agent')
  await expect(panel).toHaveAttribute('data-browser-minimized', 'false')
  await expect(panel).toHaveAttribute('data-browser-maximized', 'false')
  await panel.getByRole('button', { name: 'Minimize browser', exact: true }).click()
  await page.getByRole('button', { name: 'Switch chat' }).click()
  await expect(panel).toHaveCount(0)
  await page.getByRole('button', { name: 'Switch chat' }).click()
  await expect(panel).toHaveAttribute('data-browser-controller', 'agent')
  await expect(panel).toHaveAttribute('data-browser-minimized', 'true')
  await expect(panel).toHaveAttribute('data-browser-maximized', 'false')
})


test('browser toolbar moves actions into overflow as its width changes', async ({ page }) => {
  await page.setViewportSize({ width: 1200, height: 800 })
  await page.route('**/api/preview/session/chat-fixture', route => route.fulfill({ json: { session: { status: 'ready', url: '/noVNC/vnc_lite.html?path=api/live-view/6080/websockify', sharedWithAgent: true } } }))
  await page.route('**/api/preview/access', route => route.fulfill({ json: { url: route.request().postDataJSON().source } }))
  await page.route('**/noVNC/vnc_lite.html?**', route => route.fulfill({ contentType: 'text/html', body: '<h1>Browser</h1>' }))
  await page.goto('/chat-browser-repro.html')
  const panel = page.getByRole('region', { name: 'Chat browser', exact: true })
  await expect(panel).toHaveAttribute('data-browser-controller', 'agent')
  const toolbar = panel.locator('[data-browser-toolbar]')
  const setWidth = async (width: number) => {
    await panel.evaluate((el, value) => { el.style.transition = 'none'; el.style.width = `${value}px` }, width)
  }
  await setWidth(740)
  await expect(toolbar.getByRole('button', { name: 'Back', exact: true })).toBeVisible()
  await expect(toolbar.getByRole('button', { name: 'Take control', exact: true })).toBeVisible()
  await expect(toolbar.getByLabel('Browser view settings')).toBeVisible()
  await expect(toolbar.getByLabel('Browser menu')).toHaveCount(0)
  await setWidth(485)
  await expect(toolbar.getByRole('button', { name: 'Back', exact: true })).toBeVisible()
  await expect(toolbar.getByRole('button', { name: 'Forward', exact: true })).toBeVisible()
  await expect(toolbar.getByRole('button', { name: 'Refresh', exact: true })).toHaveCount(0)
  await toolbar.getByLabel('Browser menu').click()
  await expect(toolbar.getByRole('button', { name: 'Refresh', exact: true })).toBeVisible()
  await expect(toolbar.getByRole('button', { name: 'Take control', exact: true })).toBeVisible()
  await setWidth(350)
  await expect(toolbar.getByRole('button', { name: 'Back', exact: true })).toBeVisible()
  await expect(toolbar.locator('details').getByRole('button', { name: 'Back', exact: true })).toBeVisible()
  await setWidth(740)
  await expect(toolbar.getByLabel('Browser view settings')).toBeVisible()
  await expect(toolbar.locator('details').getByRole('button', { name: 'Back', exact: true })).toHaveCount(0)
})
