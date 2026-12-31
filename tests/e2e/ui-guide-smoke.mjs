// Run from the project root with node tests/e2e/ui-guide-smoke.mjs.
import { spawn } from 'node:child_process'
import { randomBytes } from 'node:crypto'
import { createInterface } from 'node:readline'
import { mkdir } from 'node:fs/promises'
import path from 'node:path'
import assert from 'node:assert/strict'
import { chromium, expect } from '@playwright/test'
import { createServer } from '../../apps/web/node_modules/vite/dist/node/index.js'

const __dirname = import.meta.dirname
const shots = path.resolve(__dirname, '../../.jait/shots')
const key = randomBytes(32).toString('hex')
const run = file => spawn('bun', [file], {
  env: { ...process.env, JAIT_GUIDE_KEY: key, JAIT_GUIDE_PORT: '17846' },
  stdio: ['pipe', 'pipe', 'inherit'], timeout: 50000,
})
const server = run('scripts/ui-guide.mjs')
const lines = child => createInterface({ input: child.stdout })[Symbol.asyncIterator]()
const output = lines(server)
let id = 0
async function rpc(method, params) {
  server.stdin.write(JSON.stringify({ jsonrpc: '2.0', method, id: ++id, params }) + '\n')
  const response = JSON.parse((await output.next()).value)
  assert.equal(response.id, id)
  return response.result
}
async function call(surface, action, target, failed = false) {
  const result = await rpc('tools/call', { name: 'ui.' + action, arguments: { surface, target } })
  assert.equal(result.isError, failed, result.content[0].text)
  return JSON.parse(result.content[0].text)
}

let browser, vite, terminal
try {
  await rpc('initialize', { protocolVersion: '2025-06-18' })
  server.stdin.write('{"jsonrpc":"2.0","method":"notifications/initialized"}\n')
  assert.equal((await rpc('tools/list')).tools.length, 5)
  await call('web', 'inspect', undefined, true)
  terminal = run('tests/e2e/ui-guide-terminal.ts')
  const screen = lines(terminal)
  assert.match((await screen.next()).value, /Esc stops guidance/)
  assert.equal((await call('tui', 'navigate', 'settings')).page, 'settings')
  const folder = await call('tui', 'show', 'folder')
  assert.equal(folder.selected, 'folder')
  assert.ok(!folder.actions.includes('folder'))
  await call('tui', 'activate', 'folder', true)
  assert.equal((await call('tui', 'show', 'model')).selected, 'model')
  await call('tui', 'activate', 'remember', true)
  terminal.stdin.write('takeover\n')
  let rendered = ''
  for await (const line of screen) {
    rendered += line + '\n'
    if (line.includes('guidance stopped')) break
  }
  assert.match(rendered, /→ Model/)
  console.log(rendered)
  process.env.NODE_ENV = 'development'
  process.chdir('apps/web')
  vite = await createServer({ server: { host: '127.0.0.1', port: 3179, strictPort: false, hmr: false } })
  await vite.listen()
  browser = await chromium.launch()
  const page = await browser.newPage({ viewport: { width: 1360, height: 900 } })
  page.setDefaultTimeout(8000)
  page.on('pageerror', err => console.error(err.message))
  await page.addInitScript(() => localStorage.setItem('jait-gateway-url', window.location.origin))
  await page.route('**/api/**', route => route.fulfill({ json: route.request().url().includes('/accounts')
    ? { accounts: [{ id: 'demo', displayName: 'Personal', provider: 'google' }] } : { events: [] } }))
  // Only the first navigation has to wait for Vite's cold dependency build.
  await page.goto(vite.resolvedUrls.local[0] + 'src/e2e-fixtures/ui-guide.html', { timeout: 30_000 })
  const draft = page.getByLabel('Message', { exact: true })
  await draft.fill('Keep this draft')
  page.once('dialog', dialog => dialog.accept(key))
  await page.keyboard.press('Alt+Shift+g')
  await expect(page.getByText('Pause', { exact: true })).toBeVisible()
  await call('tui', 'inspect', undefined, true)
  await mkdir(shots, { recursive: true })
  // Inspect the browser's real snapshots, including the first shrink at 1/10 speed.
  await page.evaluate(() => {
    window.guideFrames = []
    const start = document.startViewTransition.bind(document)
    document.startViewTransition = update => {
      const transition = start(update)
      transition.ready.then(() => {
        const animations = document.getAnimations().filter(a => a.effect.pseudoElement?.includes('view-transition'))
        const group = animations.find(a => a.effect.pseudoElement === '::view-transition-group(guide-chat)')
        window.guideFrames.push(animations.map(a => a.effect.pseudoElement))
        if (group && window.guideFrames.length === 1) {
          animations.forEach(a => { a.playbackRate = 0.1 })
          window.shrink = group
        }
      }, () => {})
      return transition
    }
  })
  const opening = call('web', 'navigate', 'calendar')
  await page.waitForFunction(() => window.shrink?.currentTime >= 75, undefined, { timeout: 2500 })
  const fits = await page.evaluate(() => ['old', 'new'].map(state =>
    getComputedStyle(document.documentElement, `::view-transition-${state}(guide-chat)`).objectFit))
  assert.deepEqual(fits, ['none', 'none'], 'Resizing the panel must not stretch either chat snapshot')
  await page.screenshot({ path: path.join(shots, 'mcp-guide-shrink.png') })
  await page.waitForFunction(() => window.shrink.currentTime >= 245)
  await page.screenshot({ path: path.join(shots, 'mcp-guide-arrival.png') })
  await page.evaluate(() => document.getAnimations().forEach(a => { a.playbackRate = 1 }))
  await opening
  const next = page.getByRole('button', { name: 'Next month' })
  await expect(next).toBeVisible()
  const before = await call('web', 'inspect')
  assert.ok(before.targets.includes('next') && before.month)
  assert.equal((await call('web', 'show', 'next')).month, before.month)
  await expect(next).toHaveAttribute('data-pointed', '')
  await expect(page.locator('.guide-panel')).toBeVisible()
  assert.equal(await next.evaluate(el => {
    const rect = el.getBoundingClientRect()
    return el.contains(document.elementFromPoint(rect.x + rect.width / 2, rect.y + rect.height / 2))
  }), true)
  await page.screenshot({ path: path.join(shots, 'mcp-guide-calendar.png') })
  assert.equal((await call('web', 'move', 'left')).side, 'left')
  assert.ok(await page.evaluate(() => window.guideFrames.at(-1).every(name => !name.includes('guide-page'))))
  assert.equal((await call('web', 'move', 'minimize')).minimized, true)
  await expect(draft).toBeHidden()
  assert.equal((await call('web', 'move', 'restore')).minimized, false)
  await expect(draft).toHaveValue('Keep this draft')
  await page.getByRole('button', { name: 'Pin', exact: true }).click()
  await call('web', 'move', 'right', true)
  // Clear the previous highlight before simulating a layout change. Covering a live
  // highlight pauses guidance, which is tested separately below.
  await call('web', 'show', 'missing', true)
  await expect(page.locator('[data-pointed]')).toHaveCount(0)
  // Place the next button directly under chat and verify a pin never gets overridden.
  await next.evaluate(el => Object.assign(el.style, { position: 'fixed', bottom: '100px', left: '100px' }))
  assert.match((await call('web', 'show', 'next', true)).error, /Unpin/)
  assert.equal((await call('web', 'inspect')).side, 'left')
  await page.getByRole('button', { name: 'Unpin' }).click()
  assert.equal((await call('web', 'show', 'next')).side, 'right')
  await next.evaluate(el => el.removeAttribute('style'))
  await call('web', 'show', 'missing', true)
  await expect(page.locator('[data-pointed]')).toHaveCount(0)
  // Tabbing to a covered page control should bring it into view without moving focus.
  await next.evaluate(el => Object.assign(el.style, { position: 'fixed', bottom: '100px', right: '100px' }))
  await page.getByRole('button', { name: 'Previous month' }).focus()
  await page.keyboard.press('Tab')
  await expect(next).toBeFocused()
  await expect(page.locator('.guide-panel')).toHaveAttribute('data-side', 'left')
  await expect(page.locator('html')).not.toHaveAttribute('data-guide-motion', /.+/)
  await expect(next).toBeFocused()
  await next.evaluate(el => el.removeAttribute('style'))
  await page.getByText('Resume', { exact: true }).click()
  assert.notEqual((await call('web', 'activate', 'next')).month, before.month)
  await call('web', 'navigate', 'settings')
  const pageSwitch = await page.evaluate(() => window.guideFrames.at(-1))
  assert.ok(pageSwitch.includes('::view-transition-new(guide-page)'))
  assert.ok(pageSwitch.every(name => !name.includes('guide-chat')))
  await call('web', 'navigate', 'chat')
  await expect(draft).toHaveValue('Keep this draft')
  await call('web', 'navigate', 'calendar')
  const moving = call('web', 'move', 'right', true)
  await page.waitForFunction(() => document.documentElement.dataset.guideMotion === 'panel')
  await page.evaluate(() => document.querySelector('.guide-surface').dispatchEvent(new WheelEvent('wheel', { bubbles: true })))
  await moving
  await page.getByText('Resume', { exact: true }).click()
  await call('web', 'navigate', 'chat')
  await page.emulateMedia({ reducedMotion: 'reduce' })
  await call('web', 'navigate', 'calendar')
  assert.ok(await page.evaluate(() => window.guideFrames.at(-1).every(name => name.endsWith('(root)'))))
  await page.getByText('Pause', { exact: true }).click()
  await call('web', 'activate', 'previous', true)
  await page.getByText('Resume', { exact: true }).click()
  for (const width of [390, 320]) {
    await page.setViewportSize({ width, height: 800 })
    await call('web', 'navigate', 'calendar')
    await call('web', 'move', 'minimize')
    await call('web', 'show', 'next')
    await expect(next).toBeVisible()
    assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth))
  }
  await call('web', 'navigate', 'settings')
  await expect(page.getByRole('tab', { name: 'Shortcuts' })).toBeVisible({ timeout: 15000 })
  assert.equal((await call('web', 'activate', 'shortcuts')).selected, 'shortcuts')
  await page.getByRole('tab', { name: 'General' }).click()
  await call('web', 'activate', 'tools', true)
  await page.getByText('Resume', { exact: true }).click()
  await page.evaluate(() => { document.startViewTransition = undefined })
  await call('web', 'navigate', 'chat')
  await call('web', 'navigate', 'calendar')
  await expect(next).toBeVisible()
  await call('web', 'show', 'next')
  await next.evaluate(el => { el.disabled = true })
  await expect(page.getByText('Resume', { exact: true })).toBeVisible()
  await expect(page.locator('[data-pointed]')).toHaveCount(0)
  await page.getByText('Stop', { exact: true }).click()
  await expect(draft).toHaveValue('Keep this draft')
  await expect(next).toHaveCount(0)
  console.log('MCP Web and terminal smoke passed')
} finally {
  terminal?.kill()
  server.stdin.end()
  await browser?.close()
  await vite?.close()
}
