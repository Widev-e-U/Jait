import { installSyntheticMicrophone } from './helpers/synthetic-microphone'
import path from 'node:path'
import { expect, test, type APIRequestContext, type Page } from '@playwright/test'
import { registerAgentTestUser } from './helpers/agent-user'

const api = process.env.API_URL || 'http://127.0.0.1:8100'

test.use({ launchOptions: { ignoreDefaultArgs: ['--hide-scrollbars'] } })

async function signIn(page: Page, request: APIRequestContext) {
  const token = await registerAgentTestUser(request, api, `default-chat-access-${Date.now()}`, 'default-chat-access-test-password')
  const headers = { Authorization: `Bearer ${token}` }
  await page.context().addCookies([{ name: 'jait_token', value: token, url: api, httpOnly: true, sameSite: 'Lax' }])
  await page.addInitScript(({ token, api }) => {
    localStorage.setItem('jait-auth-token', token)
    localStorage.setItem('jait-gateway-url', api)
    localStorage.setItem('theme', 'dark')
  }, { token, api })
  const theme = await request.patch(`${api}/api/auth/settings`, { headers, data: { theme: 'dark' } })
  expect(theme.ok()).toBeTruthy()
  return headers
}

test('new chat allows drafting but waits for access before sending and settings tabs stay reachable', async ({ page, request, browserName }) => {
  test.setTimeout(90_000)
  await page.setViewportSize({ width: 1000, height: 800 })
  await page.emulateMedia({ reducedMotion: 'no-preference' })
  const headers = await signIn(page, request)

  await page.goto('/settings?tab=general')
  const mode = page.getByRole('combobox', { name: 'Default chat access mode' })
  await expect(mode).toHaveText('Supervised', { timeout: 45_000 })
  const update = page.getByRole('heading', { name: 'Software Update' })
  await expect(update).toBeInViewport()
  await expect(mode).not.toBeInViewport()
  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/settings-tabs-desktop.png') })
  await mode.click()
  await page.getByRole('option', { name: 'Full access', exact: true }).click()
  await expect(mode).toHaveText('Full access')
  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/default-chat-access-settings.png') })

  const tabs = page.getByRole('tablist', { name: 'Settings tabs' })
  const changelog = tabs.getByRole('tab', { name: 'Changelog' })
  const scroll = await tabs.evaluate(el => {
    const { x, bottom } = el.getBoundingClientRect()
    return {
      x,
      bottom,
      viewport: el.clientWidth,
      content: el.scrollWidth,
      scrollbarHeight: el.offsetHeight - el.clientHeight,
      touch: matchMedia('(pointer: coarse)').matches,
    }
  })
  expect(scroll.content).toBeGreaterThan(scroll.viewport)
  await expect(page.getByRole('navigation', { name: 'Settings sections' }).getByRole('button')).toHaveCount(0)
  if (browserName === 'chromium' && !scroll.touch) {
    expect(scroll.scrollbarHeight).toBeGreaterThan(0)
    const thumbWidth = scroll.viewport * scroll.viewport / scroll.content
    const thumbCenterX = scroll.x + thumbWidth / 2
    const thumbCenterY = scroll.bottom - scroll.scrollbarHeight / 2
    await page.mouse.move(thumbCenterX, thumbCenterY)
    await page.mouse.down()
    await page.mouse.move(thumbCenterX + scroll.viewport - thumbWidth + 5, thumbCenterY, { steps: 10 })
    await page.mouse.up()
  } else {
    await tabs.hover()
    await page.mouse.wheel(scroll.content - scroll.viewport + 100, 0)
  }
  await expect(changelog).toBeInViewport({ ratio: 1 })
  await changelog.click()
  await expect(changelog).toHaveAttribute('aria-selected', 'true')

  await page.goto('/')
  await page.getByRole('button', { name: 'Skip for now', exact: true }).click({ timeout: 45_000 })
  const newChat = page.getByRole('button', { name: 'New chat', exact: true })
  const openHere = page.getByRole('menuitem', { name: 'Open here', exact: true })
  const composer = page.locator('[role="textbox"][contenteditable="true"]')
  const supervised = page.getByRole('button', { name: 'Runtime: Supervised' })
  const fullAccess = page.getByRole('button', { name: 'Runtime: Full access' })
  await expect(fullAccess).toBeVisible({ timeout: 45_000 })
  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/default-chat-access-composer.png') })

  // Simulate another tab changing the account setting while this tab is open.
  const saved = await request.patch(`${api}/api/auth/settings`, { headers, data: { default_chat_runtime_mode: 'supervised' } })
  expect(saved.ok()).toBeTruthy()
  const send = page.getByRole('button', { name: 'Send message', exact: true })
  await installSyntheticMicrophone(page)
  await page.route('**/api/voice/transcribe-audio', async route => {
    expect(route.request().postDataJSON()).not.toHaveProperty('provider')
    await route.fulfill({ json: { text: 'and include the tests' } })
  })
  const release = Promise.withResolvers<void>()
  await page.route('**/api/auth/settings', async route => {
    await release.promise
    await route.fulfill({ status: 503 })
  }, { times: 1 })
  try {
    await newChat.click()
    await openHere.click()
    await expect(fullAccess).toHaveCount(0)
    await expect(supervised).toHaveCount(0)
    await composer.fill('Review the changes')
    await expect(send).toBeDisabled()
    await expect(send).toHaveAttribute('aria-busy', 'true')
    await composer.press('Enter')
    await expect(composer).toHaveText('Review the changes')
    await page.getByRole('button', { name: /^(Voice input|Dictate)$/ }).click()
    const voiceSend = page.getByRole('button', { name: 'Stop recording and send' })
    await expect(voiceSend).toBeDisabled()
    // Let the synthetic microphone produce samples before stopping WebM.
    await page.waitForTimeout(300)
    await page.getByRole('button', { name: 'Finish dictation' }).click()
    await expect(composer).toContainText('and include the tests')
    await expect(send).toBeDisabled()
    await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/chat-access-loading.png') })
  } finally {
    release.resolve()
  }
  const error = page.getByRole('alert').filter({ hasText: 'Could not load the default chat access mode.' })
  await expect(error).toBeVisible()
  await expect(composer).toHaveText('Review the changes and include the tests')
  await expect(send).toBeDisabled()
  await composer.press('Enter')
  await page.getByRole('button', { name: 'Retry', exact: true }).click()
  await expect(supervised).toBeVisible()
  await expect(composer).toHaveText('Review the changes and include the tests')
  await expect(send).toBeEnabled()
})

test('a draft typed during startup survives access confirmation', async ({ page, request }) => {
  test.setTimeout(90_000)
  await signIn(page, request)
  // Defer reading settings after the response arrives. Cold dev bundles can take
  // longer to load than the real request timeout, even on a healthy gateway.
  await page.addInitScript(() => {
    const ready = new Promise<void>(resolve => window.addEventListener('release-settings', () => resolve(), { once: true }))
    const readJson = Response.prototype.json
    Response.prototype.json = async function () {
      const data = await readJson.call(this)
      if (this.url.endsWith('/api/auth/settings')) await ready
      return data
    }
  })
  const composer = page.locator('[role="textbox"][contenteditable="true"]')
  const send = page.getByRole('button', { name: 'Send message', exact: true })
  await page.goto('/')
  await composer.fill('Draft during startup')
  await expect(send).toBeDisabled()
  await expect(send).toHaveAttribute('aria-busy', 'true')
  await composer.press('Enter')
  await page.evaluate(() => window.dispatchEvent(new Event('release-settings')))
  await page.getByRole('button', { name: 'Skip for now', exact: true }).click()
  await expect(page.getByRole('button', { name: 'Runtime: Supervised' })).toBeVisible()
  await expect(composer).toHaveText('Draft during startup')
  await expect(send).toBeEnabled()
})

test.describe('touch settings navigation', () => {
  test.use({ viewport: { width: 390, height: 740 }, hasTouch: true, isMobile: true })
  test.skip(({ browserName }) => browserName !== 'chromium', 'Native touch input uses Chromium CDP')

  test('swiping the tabs reveals more settings sections', async ({ page, request }) => {
    test.setTimeout(90_000)
    await signIn(page, request)
    await page.goto('/settings?tab=general')

    const tabs = page.getByRole('tablist', { name: 'Settings tabs' })
    const general = tabs.getByRole('tab', { name: 'General' })
    const changelog = tabs.getByRole('tab', { name: 'Changelog' })
    await expect(tabs).toBeVisible({ timeout: 45_000 })
    await expect(general).toBeInViewport()
    await expect(changelog).not.toBeInViewport()
    await expect(tabs).toHaveCSS('scrollbar-width', 'none')
    await expect(page.getByRole('navigation', { name: 'Settings sections' }).getByRole('button')).toHaveCount(0)

    const { x, y, width, height } = (await tabs.boundingBox())!
    const cdp = await page.context().newCDPSession(page)
    const swipe = async () => {
      const touch = (clientX: number) => [{ x: clientX, y: y + height / 2 }]
      await cdp.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: touch(x + width - 18) })
      for (const fraction of [0.2, 0.4, 0.6, 0.8, 1]) {
        await cdp.send('Input.dispatchTouchEvent', {
          type: 'touchMove',
          touchPoints: touch(x + width - 18 - fraction * (width - 36)),
        })
      }
      await cdp.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] })
    }
    await swipe()
    await expect(general).not.toBeInViewport()
    await swipe()
    await swipe()
    await swipe()
    await expect(changelog).toBeInViewport({ ratio: 1 })
    await changelog.tap()
    await expect(changelog).toHaveAttribute('aria-selected', 'true')
    await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/settings-tabs-mobile.png') })
  })
})
