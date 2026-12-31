/**
 * Browser smoke against the Rust gateway binary alone (no Node gateway).
 *
 * One-command runner (launches an isolated Rust binary serving the built web
 * UI on the same port as the API, then runs this spec plus the re-pointed
 * suites):
 *   node tests/e2e/scripts/run-rust-gateway-smoke.mjs
 *
 * Or manually: start the binary with JAIT_RUST_APPLICATION=1, JAIT_WEB_DIR
 * pointing at apps/web/dist and JAIT_RUST_SMOKE_PROJECT_ROOT set to its
 * JAIT_RUST_PROJECT_ROOT, then run with FRONTEND_URL and API_URL both set to
 * the binary's origin.
 */
import { spawn } from 'node:child_process'
import { mkdir, mkdtemp, readFile, writeFile } from 'node:fs/promises'
import { createRequire } from 'node:module'
import { resolve } from 'node:path'
import { expect, test, type Page } from '@playwright/test'
import { registerAgentTestUser } from './helpers/agent-user'

const API_URL = process.env.API_URL || 'http://127.0.0.1:8100'
const PASSWORD = 'rust-smoke-test-password'
// Directory the gateway under test serves as its project root; when set, the
// smoke plants a real file there so file browsing lists something concrete.
const SMOKE_PROJECT_ROOT = process.env.JAIT_RUST_SMOKE_PROJECT_ROOT

async function dismissFirstProjectSetup(page: Page) {
  // The first-project dialog appears on some entry paths (token-injected
  // sessions landing on '/') but not after a form login; dismiss if present.
  await page.getByRole('button', { name: 'Skip for now', exact: true }).click({ timeout: 3000 }).catch(() => {})
}

// The Docker fixture simulates Chromium's wire replies. Also exercise the exact
// isolated-world function the Rust binary embeds against a real Chromium DOM.
test('Rust preview inspection distinguishes hidden and visible targets without reading input values', async ({ page }) => {
  const source = await readFile(resolve(__dirname, '../../packages/gateway-rust/src/runtime/preview_inspect.js'), 'utf8')
  await page.setContent('<button id="ready" hidden>Save</button><input type="password" value="private-fixture-value">')
  await page.addScriptTag({ content: source })
  const inspect = (selector: string, url = page.url()) => page.evaluate(({ url, selector }) => {
    const inspectPreview = (window as unknown as {
      inspectPreview: (url: string, selector: string) => { target: { found: boolean, visible?: boolean } } | null
    }).inspectPreview
    return inspectPreview(url, selector)
  }, { url, selector })
  expect(await inspect('#ready', 'https://other.invalid/')).toBeNull()
  expect((await inspect('#absent'))?.target.found).toBe(false)
  expect((await inspect('#ready'))?.target).toMatchObject({ found: true, visible: false })
  await page.locator('#ready').evaluate(element => element.removeAttribute('hidden'))
  expect((await inspect('#ready'))?.target).toMatchObject({ found: true, visible: true })
  expect(JSON.stringify(await inspect('input'))).not.toContain('private-fixture-value')
})

test('Rust preview fills only a stable password field and protects the value during review', async ({ page }) => {
  const url = 'https://login-fixture.invalid/'
  await page.route(url, route => route.fulfill({ contentType: 'text/html', body: `
    <form method="post">
      <input id="user" type="email">
      <input id="pw" name="pw" type="password">
      <button id="submit" type="submit">Continue</button>
    </form><output></output>` }))
  await page.goto(url)
  await page.addScriptTag({ path: resolve(__dirname, '../../packages/gateway-rust/src/runtime/preview_inspect.js') })
  await page.evaluate(() => {
    document.querySelector('form')!.addEventListener('submit', event => {
      event.preventDefault()
      const data = new FormData(event.currentTarget as HTMLFormElement)
      document.title = data.get('pw') === ' fixture password ' ? 'Submitted' : 'Missing password'
    })
    document.querySelector<HTMLInputElement>('#pw')!.addEventListener('input', event => {
      document.querySelector('output')!.textContent = (event as InputEvent).data ?? 'filled'
    })
  })
  const inspect = (selector: string, operation: Record<string, unknown> | null) =>
    page.evaluate(({ selector, operation }) => {
      const { inspectPreview } = window as unknown as {
        inspectPreview: (url: string, selector: string, operation: Record<string, unknown> | null) => unknown
      }
      return inspectPreview(location.href, selector, operation)
    }, { selector, operation })
  const fill = { kind: 'fill', value: ' fixture password ', password: true }
  expect(await inspect('#user', fill)).toBeNull()
  expect(await inspect('#pw', { kind: 'fill', value: 'ordinary text' })).toBeNull()
  const result = await inspect('#pw', fill)
  expect(result).toMatchObject({ page: { interactionApplied: true }, target: null })
  await expect(page.locator('#pw')).toHaveValue(fill.value)
  await expect(page.locator('output')).toHaveText('filled')
  await expect(page).toHaveTitle('')
  const review = await inspect('#submit', { kind: 'reviewClick', ticket: 'fixture' }) as { page: { clickReview: object } }
  expect(review).toMatchObject({ page: { clickReview: { fields: [{ name: 'pw', value: '[protected]' }] } } })
  expect(JSON.stringify([result, review, await inspect('#pw', null)])).not.toContain(fill.value.trim())

  const click = { kind: 'click', review: review.page.clickReview }
  expect(await inspect('#submit', { ...click, ticket: 'unapproved' })).toBeNull()
  await expect(page).toHaveTitle('')
  expect(await inspect('#submit', { ...click, ticket: 'fixture' })).toEqual({ clickApplied: true })
  await expect(page).toHaveTitle('Submitted')

  await page.locator('#user').focus()
  await page.locator('#pw').evaluate((field: HTMLInputElement) => {
    field.value = ''
    field.addEventListener('focus', () => { field.type = 'text' })
  })
  expect(await inspect('#pw', fill)).toBeNull()
  await expect(page.locator('#pw')).toHaveValue('')
})

test('Rust preview reviews the associated submit control and requires fresh consent after label reassociation', async ({ page }) => {
  const url = 'https://label-fixture.invalid/form'
  await page.route(url, route => route.fulfill({ contentType: 'text/html', body: `<!doctype html>
    <form action="/save" method="post">
      <label id="submit-label" for="first">Save changes</label>
      <button id="first" type="submit">Save</button>
      <button id="second" type="submit">Save</button>
      <input name="title" value="Draft">
      <input name="token" type="hidden" value="private-fixture-token">
      <fieldset disabled><input name="omitted" value="Disabled"></fieldset>
      <input value="Unnamed">
    </form><output id="result">idle</output>` }))
  await page.goto(url)
  await page.evaluate(() => document.querySelector('form')!.addEventListener('submit', event => {
    event.preventDefault()
    document.querySelector('output')!.textContent = event.submitter?.id ?? 'unknown'
  }))
  await page.addScriptTag({ path: resolve(__dirname, '../../packages/gateway-rust/src/runtime/preview_inspect.js') })
  type Review = Record<string, unknown>
  type Operation = { kind: 'reviewClick' | 'click', ticket: string, review?: Review }
  const inspect = (operation: Operation) => page.evaluate(operation => {
    const { inspectPreview } = window as unknown as { inspectPreview: (
      url: string, selector: string, operation: Operation,
    ) => { page?: { clickReview: Review }, clickApplied?: boolean } | null }
    return inspectPreview(location.href, '#submit-label', operation)
  }, operation)

  const requireGateway = createRequire(resolve(__dirname, '../../packages/gateway/package.json'))
  const { readBrowserClickReview } = requireGateway('./src/surfaces/browser-cursor.cjs')
  const reference = await readBrowserClickReview(page, '#first')
  const review = (await inspect({ kind: 'reviewClick', ticket: 'original' }))?.page?.clickReview
  expect(review).toMatchObject({ kind: 'submit', method: 'POST', destination: new URL('/save', url).href,
    fields: [{ name: 'title', value: 'Draft' }, { name: 'token', value: '[protected]' }] })
  expect(review?.fields).toEqual(reference.fields)
  expect(JSON.stringify(review)).not.toContain('private-fixture-token')

  await page.locator('#submit-label').evaluate(label => label.setAttribute('for', 'second'))
  expect(await inspect({ kind: 'click', ticket: 'original', review })).toBeNull()
  await expect(page.locator('#result')).toHaveText('idle')
  const updated = (await inspect({ kind: 'reviewClick', ticket: 'updated' }))?.page?.clickReview
  expect(updated).toEqual(review)
  expect(await inspect({ kind: 'click', ticket: 'updated', review: updated })).toEqual({ clickApplied: true })
  await expect(page.locator('#result')).toHaveText('second')
})

test('Rust gateway browser smoke: login, projects, chat, threads, settings, terminal, files', async ({ page, request }) => {
  test.setTimeout(180_000)
  await page.setViewportSize({ width: 1280, height: 800 })
  const username = `rust-smoke-${Date.now()}`
  const token = await registerAgentTestUser(request, API_URL, username, PASSWORD)
  const headers = { Authorization: `Bearer ${token}` }

  const localPath = SMOKE_PROJECT_ROOT || resolve(__dirname, '../../.jait/artifacts/rust-smoke-repo')
  if (SMOKE_PROJECT_ROOT) {
    await mkdir(SMOKE_PROJECT_ROOT, { recursive: true })
    await writeFile(resolve(SMOKE_PROJECT_ROOT, 'smoke-note.txt'), 'rust smoke file\n')
  }

  const repoResponse = await request.post(`${API_URL}/api/repos`, {
    headers,
    data: { name: 'Rust Smoke Repository', localPath },
  })
  expect(repoResponse.ok(), await repoResponse.text()).toBeTruthy()
  const { repo } = await repoResponse.json()

  const sessionResponse = await request.post(`${API_URL}/api/sessions`, {
    headers,
    data: { name: 'Rust smoke investigation' },
  })
  expect(sessionResponse.ok(), await sessionResponse.text()).toBeTruthy()
  const smokeSession = await sessionResponse.json()

  let terminalId: string | undefined
  try {
    // Login through the real sign-in form (not a stored token).
    await page.goto('/')
    await expect(page.getByText('Sign in to Jait.', { exact: true })).toBeVisible({ timeout: 45_000 })
    await page.locator('#login-username').fill(username)
    await page.locator('#login-password').fill(PASSWORD)
    await page.getByRole('button', { name: 'Login', exact: true }).click()
    await expect(page.getByRole('button', { name: 'New chat', exact: true })).toBeVisible({ timeout: 45_000 })
    await dismissFirstProjectSetup(page)

    // The API-created chat shows up in the signed-in workspace.
    await expect(page.getByText('Rust smoke investigation').first()).toBeVisible({ timeout: 30_000 })

    // Settings render against the Rust binary.
    await page.goto('/settings?tab=general')
    await expect(page.getByRole('combobox', { name: 'Default chat access mode' })).toBeVisible({ timeout: 45_000 })
    await expect(page.getByRole('heading', { name: 'Software Update' })).toBeVisible()

    // New chat reaches a composer with a runtime mode.
    await page.goto('/')
    await dismissFirstProjectSetup(page)
    await page.getByRole('button', { name: 'New chat', exact: true }).click({ timeout: 45_000 })
    await page.getByRole('menuitem', { name: 'Open here', exact: true }).click()
    await expect(page.locator('[role="textbox"][contenteditable="true"]')).toBeVisible({ timeout: 45_000 })
    await expect(page.getByRole('button', { name: /^Runtime:/ })).toBeVisible()

    // Threads page lists the repository created above.
    await page.goto('/threads')
    await expect(page.getByRole('heading', { name: 'What do you want to build?' })).toBeVisible({ timeout: 45_000 })
    await page.getByRole('navigation', { name: 'Workspace tools' }).getByRole('button', { name: 'Repositories' }).click()
    await expect(page.getByText('Rust Smoke Repository').first()).toBeVisible({ timeout: 30_000 })

    // Terminal in the owned session executes a real command.
    const terminalResponse = await request.post(`${API_URL}/api/terminals`, {
      headers,
      data: { sessionId: smokeSession.id, projectRoot: localPath },
    })
    expect(terminalResponse.ok(), await terminalResponse.text()).toBeTruthy()
    terminalId = (await terminalResponse.json()).id
    await page.waitForTimeout(1500)
    const execution = await request.post(`${API_URL}/api/terminals/${terminalId}/execute`, {
      headers,
      data: { command: 'echo rust-smoke-terminal-ok', timeout: 15000 },
    })
    expect(execution.ok(), await execution.text()).toBeTruthy()
    const executionBody = await execution.json()
    expect(executionBody.ok).toBe(true)
    expect(executionBody.output).toContain('rust-smoke-terminal-ok')
    expect(executionBody.exitCode).toBe(0)

    // File browsing lists the planted file in the served project root.
    if (SMOKE_PROJECT_ROOT) {
      const browse = await request.get(`${API_URL}/api/filesystem/browse?path=${encodeURIComponent(SMOKE_PROJECT_ROOT)}`, { headers })
      expect(browse.ok(), await browse.text()).toBeTruthy()
      const body = await browse.json()
      expect(body.entries).toContainEqual(expect.objectContaining({ name: 'smoke-note.txt', type: 'file' }))
    }
  } finally {
    if (terminalId) await request.delete(`${API_URL}/api/terminals/${terminalId}`, { headers }).catch(() => {})
    await request.delete(`${API_URL}/api/sessions/${smokeSession.id}`, { headers }).catch(() => {})
    await request.delete(`${API_URL}/api/repos/${repo.id}`, { headers }).catch(() => {})
  }
})

test('Rust gateway browser smoke: project files and interactive terminal', async ({ page, request }) => {
  if (!SMOKE_PROJECT_ROOT) {
    test.skip(true, 'Requires the isolated Rust smoke project root')
    return
  }
  test.setTimeout(90_000)
  const username = `rust-workspace-smoke-${Date.now()}`
  const token = await registerAgentTestUser(request, API_URL, username, PASSWORD)
  const headers = { Authorization: `Bearer ${token}` }
  const fixtureDirectory = resolve(SMOKE_PROJECT_ROOT, 'workspace-smoke-folder')
  await mkdir(fixtureDirectory, { recursive: true })
  await writeFile(resolve(fixtureDirectory, 'workspace-smoke.txt'), 'rust browser smoke file\n')

  const projectResponse = await request.post(`${API_URL}/api/projects`, {
    headers,
    data: { rootPath: SMOKE_PROJECT_ROOT, nodeId: 'gateway', title: 'Rust Workspace Smoke' },
  })
  expect(projectResponse.ok(), await projectResponse.text()).toBeTruthy()
  const { id: projectId } = await projectResponse.json() as { id: string }
  let terminalId: string | undefined
  try {
    const sessionResponse = await request.post(`${API_URL}/api/projects/${projectId}/sessions`, {
      headers,
      data: { name: 'Workspace smoke chat' },
    })
    expect(sessionResponse.ok(), await sessionResponse.text()).toBeTruthy()
    const { id: sessionId } = await sessionResponse.json() as { id: string }
    const selection = await request.post(`${API_URL}/api/projects/select`, {
      headers,
      data: { projectId, sessionId },
    })
    expect(selection.ok(), await selection.text()).toBeTruthy()

    await page.setViewportSize({ width: 1440, height: 900 })
    await page.addInitScript(() => window.localStorage.setItem('jait.viewMode', 'developer'))
    await page.goto('/')
    await page.locator('#login-username').fill(username)
    await page.locator('#login-password').fill(PASSWORD)
    await page.getByRole('button', { name: 'Login', exact: true }).click()
    await dismissFirstProjectSetup(page)

    const files = page.getByRole('button', { name: 'Files', exact: true })
    await expect(files).toBeVisible()
    if (await files.getAttribute('aria-pressed') !== 'true') await files.click()
    await page.getByText('workspace-smoke-folder', { exact: true }).click()
    await expect(page.getByText('workspace-smoke.txt', { exact: true })).toBeVisible()

    const terminal = page.getByRole('button', { name: 'Terminal', exact: true })
    if (await terminal.getAttribute('aria-pressed') !== 'true') await terminal.click()
    const created = page.waitForResponse(response =>
      new URL(response.url()).pathname === '/api/terminals' && response.request().method() === 'POST',
    )
    await page.getByLabel('New terminal', { exact: true }).click()
    const response = await created
    expect(response.ok(), await response.text()).toBeTruthy()
    terminalId = (await response.json()).id

    const input = page.getByRole('textbox', { name: 'Terminal input' })
    await expect(input).toBeVisible()
    await input.focus()
    // The marker is absent from the command echo and appears only after execution.
    await page.keyboard.type("printf '%s%s\\n' browser-terminal- executed")
    await page.keyboard.press('Enter')
    await expect(page.getByText('browser-terminal-executed', { exact: true })).toBeVisible({ timeout: 15_000 })
  } finally {
    if (terminalId) await request.delete(`${API_URL}/api/terminals/${terminalId}`, { headers }).catch(() => {})
    await request.delete(`${API_URL}/api/projects/${projectId}`, { headers }).catch(() => {})
  }
})

test('Rust gateway browser smoke: streamed chat waits for file and terminal approval', async ({ page, request }, testInfo) => {
  const projectBase = SMOKE_PROJECT_ROOT
  test.skip(!projectBase, 'Requires the isolated Rust gateway smoke runner')
  if (!projectBase) return
  test.setTimeout(120_000)

  const projectRoot = await mkdtemp(resolve(projectBase, 'chat-consent-'))
  await mkdir(testInfo.outputDir, { recursive: true })
  const modelAddress = testInfo.outputPath('model.address')
  const model = spawn(process.execPath, [
    resolve(__dirname, '../../packages/gateway-rust/tooling/smoke/mock-model.mjs'),
    modelAddress,
  ], { env: {}, stdio: ['ignore', 'ignore', 'pipe'] })
  let modelError = ''
  model.stderr?.on('data', chunk => { modelError += String(chunk) })
  model.on('error', error => { modelError += error.message })
  const modelClosed = new Promise<void>(resolve => model.once('close', () => resolve()))
  try {
    let modelBase = ''
    await expect.poll(async () => {
      if (modelError) throw new Error(modelError)
      modelBase = (await readFile(modelAddress, 'utf8').catch((error: NodeJS.ErrnoException) => {
        if (error.code !== 'ENOENT') throw error
        return ''
      })).trim()
      return modelBase
    }).toMatch(/^http:\/\/127\.0\.0\.1:\d+\/v1$/)
    const token = await registerAgentTestUser(request, API_URL, `rust-chat-consent-${Date.now()}`, PASSWORD)
    const headers = { Authorization: `Bearer ${token}` }
    const settings = await request.patch(`${API_URL}/api/auth/settings`, {
      headers,
      data: {
        api_keys: { OPENAI_BASE_URL: modelBase, OPENAI_API_KEY: 'test-fixture-key' },
        selected_model: 'smoke-model',
        default_chat_runtime_mode: 'supervised',
      },
    })
    expect(settings.ok()).toBeTruthy()
    const projectResponse = await request.post(`${API_URL}/api/projects`, {
      headers,
      data: { title: 'Consent smoke project', rootPath: projectRoot, nodeId: 'gateway' },
    })
    expect(projectResponse.ok(), await projectResponse.text()).toBeTruthy()
    const { id: projectId } = await projectResponse.json() as { id: string }
    const sessionResponse = await request.post(`${API_URL}/api/projects/${projectId}/sessions`, {
      headers,
      data: { name: 'Consent smoke chat' },
    })
    expect(sessionResponse.ok(), await sessionResponse.text()).toBeTruthy()
    const { id: sessionId } = await sessionResponse.json() as { id: string }

    let gatewaySocketAuthenticated = false
    const events: string[] = []
    const replies: string[] = []
    let reply = ''
    let pendingConsent: string | undefined
    page.on('websocket', socket => {
      if (new URL(socket.url()).host !== new URL(API_URL).host) return
      socket.on('framereceived', ({ payload }) => {
        const frame = JSON.parse(payload.toString())
        if (frame.type === 'session.created' && frame.payload?.authenticated === true) {
          gatewaySocketAuthenticated = true
        }
        if (frame.sessionId !== sessionId) return
        const data = frame.payload
        if (frame.type === 'tool.call') events.push('call')
        if (frame.type === 'consent.required') {
          pendingConsent = data.id
          events.push('requested')
        }
        if (frame.type === 'consent.resolved') {
          events.push(pendingConsent && data.requestId === pendingConsent && data.approved === true ? 'approved' : 'unexpected decision')
          pendingConsent = undefined
        }
        if (frame.type === 'terminal.execution' && !events.includes('terminal')) events.push('terminal')
        if (frame.type === 'message.delta' && data.content) {
          if (!reply) events.push('streaming')
          reply += data.content
        }
        if (frame.type === 'message.complete') {
          replies.push(reply)
          reply = ''
          events.push('complete')
        }
      })
    })
    await page.addInitScript(savedToken => window.localStorage.setItem('jait-auth-token', savedToken), token)
    await page.goto(`/chat?sessionId=${sessionId}`)
    await dismissFirstProjectSetup(page)
    await expect.poll(() => gatewaySocketAuthenticated, { timeout: 15_000 }).toBe(true)
    await page.locator('[role="textbox"][contenteditable="true"]').fill('write the smoke note')
    await page.getByRole('button', { name: 'Send message', exact: true }).click()

    const approval = page.getByRole('region', { name: 'Tool approval' })
    const approveOnce = approval.getByRole('button', { name: 'Approve once', exact: true })
    await expect(approveOnce).toBeVisible({ timeout: 25_000 })
    const note = resolve(projectRoot, 'smoke-note.txt')
    await expect(readFile(note, 'utf8')).rejects.toMatchObject({ code: 'ENOENT' })
    await expect.poll(() => events).toEqual(['call', 'requested'])
    await approveOnce.click()
    await expect(page.getByText(/^The tool finished\./)).toBeVisible({ timeout: 25_000 })
    expect(await readFile(note, 'utf8')).toBe('written by the smoke model\n')

    await page.locator('[role="textbox"][contenteditable="true"]').fill('run the smoke terminal')
    await page.getByRole('button', { name: 'Send message', exact: true }).click()
    await expect(approveOnce).toBeVisible({ timeout: 25_000 })
    const terminalNote = resolve(projectRoot, 'terminal-smoke.txt')
    await expect(readFile(terminalNote, 'utf8')).rejects.toMatchObject({ code: 'ENOENT' })
    const fileTurn = ['call', 'requested', 'approved', 'streaming', 'complete']
    await expect.poll(() => events).toEqual([...fileTurn, 'call', 'requested'])
    // A reconnect must restore this exact approval without replaying the tool.
    const requestId = pendingConsent
    expect(requestId).toBeTruthy()
    gatewaySocketAuthenticated = false
    await page.reload()
    await expect.poll(() => gatewaySocketAuthenticated, { timeout: 15_000 }).toBe(true)
    await expect(approveOnce).toBeVisible({ timeout: 15_000 })
    const restored = await request.get(`${API_URL}/api/consent/${requestId}`, { headers })
    expect(restored.status()).toBe(200)
    expect(await restored.json()).toMatchObject({ id: requestId, status: 'pending' })
    await expect(readFile(terminalNote, 'utf8')).rejects.toMatchObject({ code: 'ENOENT' })
    expect(events).toEqual([...fileTurn, 'call', 'requested'])
    await approveOnce.click()
    await expect(page.getByText(/^The tool finished\./)).toHaveCount(2, { timeout: 25_000 })
    expect(await readFile(terminalNote, 'utf8')).toBe('terminal-smoke-ok\n')
    await expect.poll(() => events).toEqual([
      ...fileTurn, 'call', 'requested', 'approved', 'terminal', 'streaming', 'complete',
    ])
    for (const text of replies) expect(text).toMatch(/^The tool finished\./)
  } finally {
    model.kill()
    await modelClosed
  }
})

// Run with run-rust-gateway-smoke.mjs --fixture-acp rust-gateway-smoke.spec.ts
// The adapter only echoes decisions. No real provider or shell is involved.
test('Rust gateway browser smoke: ACP permission decisions reach the adapter', async ({ page, request }) => {
  test.skip(process.env.JAIT_RUST_ACP_FIXTURE !== '1' || !SMOKE_PROJECT_ROOT, 'Requires the isolated ACP fixture')
  test.setTimeout(90_000)
  const token = await registerAgentTestUser(request, API_URL, `rust-acp-${Date.now()}`, PASSWORD)
  const headers = { Authorization: `Bearer ${token}` }
  const settings = await request.patch(`${API_URL}/api/auth/settings`, {
    headers, data: { api_keys: { JAIT_CHAT_PROVIDER: 'acp' }, default_chat_runtime_mode: 'supervised' },
  })
  expect(settings.ok()).toBeTruthy()
  const session = await request.post(`${API_URL}/api/sessions`, { headers, data: {} })
  expect(session.ok()).toBeTruthy()
  const { id } = await session.json()
  const events: string[] = []
  let pending: string | undefined
  let authenticated = false
  let text = ''
  page.on('websocket', socket => {
    if (new URL(socket.url()).host !== new URL(API_URL).host) return
    socket.on('framereceived', ({ payload }) => {
      const frame = JSON.parse(payload.toString())
      if (frame.type === 'session.created' && frame.payload?.authenticated) authenticated = true
      if (frame.sessionId !== id) return
      if (frame.type === 'consent.required') {
        pending = frame.payload.id
        events.push(frame.payload.toolName)
      }
      if (frame.type === 'consent.resolved') {
        events.push(pending && pending === frame.payload.requestId ? String(frame.payload.approved) : 'unmatched')
        pending = undefined
      }
      if (frame.type === 'message.delta') text += frame.payload.content
      if (frame.type === 'message.complete') {
        events.push(text)
        text = ''
      }
    })
  })
  await page.addInitScript(savedToken => window.localStorage.setItem('jait-auth-token', savedToken), token)
  await page.goto(`/chat?sessionId=${id}`)
  await dismissFirstProjectSetup(page)
  await expect.poll(() => authenticated).toBe(true)
  for (const approve of [false, true]) {
    events.length = 0
    await page.locator('[role="textbox"][contenteditable="true"]').fill('Inspect the fixture')
    await page.getByRole('button', { name: 'Send message', exact: true }).click()
    const approval = page.getByRole('region', { name: 'Tool approval' })
    await expect(approval).toBeVisible({ timeout: 15_000 })
    await expect.poll(() => events).toEqual(['Inspect smoke fixture'])
    expect(text).toBe('')
    await approval.getByRole('button', { name: approve ? 'Approve once' : 'Reject', exact: true }).click()
    const reply = `Fixture decision ${approve ? 'approved' : 'rejected'}`
    await expect.poll(() => events).toEqual(['Inspect smoke fixture', String(approve), reply])
    await expect(page.getByText(reply, { exact: true }).first()).toBeVisible()
  }
})

test('Rust gateway browser smoke: ACP terminal consent and turn cancellation', async ({ page, request }) => {
  test.skip(process.env.JAIT_RUST_ACP_FIXTURE !== '1' || !SMOKE_PROJECT_ROOT, 'Requires the isolated ACP fixture')
  if (!SMOKE_PROJECT_ROOT) return
  test.setTimeout(120_000)
  const root = await mkdtemp(resolve(SMOKE_PROJECT_ROOT, 'acp-'))
  const token = await registerAgentTestUser(request, API_URL, `rust-terminal-${Date.now()}`, PASSWORD)
  const headers = { Authorization: `Bearer ${token}` }
  const settings = await request.patch(`${API_URL}/api/auth/settings`, {
    headers, data: { api_keys: { JAIT_CHAT_PROVIDER: 'acp' }, default_chat_runtime_mode: 'supervised' },
  })
  expect(settings.ok()).toBeTruthy()
  const project = await request.post(`${API_URL}/api/projects`, {
    headers, data: { title: 'ACP fixture', rootPath: root, nodeId: 'gateway' },
  })
  expect(project.ok()).toBeTruthy()
  const session = await request.post(`${API_URL}/api/projects/${(await project.json()).id}/sessions`, {
    headers, data: { name: 'Scoped terminal' },
  })
  expect(session.ok()).toBeTruthy()
  const { id } = await session.json()
  const events: string[] = []
  const terminals: {
    terminalId: string
    execution: {
      command: string
      executionId: string
      completedAt: string | null
      outputOffset: number
      outputEndOffset: number | null
    } | null
  }[] = []
  let pending: string | undefined
  let authenticated = false
  let text = ''
  page.on('websocket', socket => {
    if (new URL(socket.url()).host !== new URL(API_URL).host) return
    socket.on('framereceived', ({ payload }) => {
      const frame = JSON.parse(payload.toString())
      if (frame.type === 'session.created' && frame.payload?.authenticated) authenticated = true
      if (frame.sessionId !== id) return
      if (frame.type === 'consent.required') {
        pending = frame.payload.id
        events.push(frame.payload.toolName, frame.payload.preview.command)
      }
      if (frame.type === 'consent.resolved') {
        events.push(pending && pending === frame.payload.requestId ? String(frame.payload.approved) : 'unmatched')
        pending = undefined
      }
      if (frame.type === 'terminal.execution') {
        if (!terminals.length) events.push('terminal')
        terminals.push(frame.payload)
      }
      if (frame.type === 'message.delta') text += frame.payload.content
      if (frame.type === 'message.complete') {
        events.push(text)
        text = ''
      }
    })
  })
  await page.addInitScript(savedToken => window.localStorage.setItem('jait-auth-token', savedToken), token)
  await page.goto(`/chat?sessionId=${id}`)
  await dismissFirstProjectSetup(page)
  await expect.poll(() => authenticated).toBe(true)
  for (const action of ['reject', 'approve', 'cancel']) {
    events.length = 0
    terminals.length = 0
    const approve = action !== 'reject'
    const cancel = action === 'cancel'
    const command = cancel ? 'echo started > started.txt && sleep 4 && echo leaked > leaked.txt' : 'echo approved > approved.txt && cat approved.txt'
    const marker = resolve(root, cancel ? 'started.txt' : 'approved.txt')
    await page.locator('[role="textbox"][contenteditable="true"]').fill(`Request fixture terminal${cancel ? ' end early' : ''}`)
    await page.getByRole('button', { name: 'Send message', exact: true }).click()
    const approval = page.getByRole('region', { name: 'Tool approval' })
    await expect(approval).toBeVisible({ timeout: 15_000 })
    await expect.poll(() => events).toEqual(['terminal.run', command])
    if (action === 'reject') {
      // Neither a notification batch nor a session grant may run this command.
      // Leave the grant enabled to exercise the next two turns as well.
      const requestId = pending
      expect(requestId).toBeTruthy()
      for (const path of [`${requestId}/approve-all`, `pending/${id}/approve-all`]) {
        const batch = await request.post(`${API_URL}/api/consent/${path}`, { headers, data: {} })
        if (path === `${requestId}/approve-all`) {
          expect(batch.status()).toBe(409)
          expect(await batch.json()).toMatchObject({ error: 'INDIVIDUAL_APPROVAL_REQUIRED' })
        } else {
          expect(batch.status()).toBe(200)
          expect(await batch.json()).toMatchObject({ approvedCount: 0, requestIds: [] })
        }
        const current = await request.get(`${API_URL}/api/consent/${requestId}`, { headers })
        expect(current.ok()).toBeTruthy()
        expect(await current.json()).toMatchObject({ id: requestId, status: 'pending' })
      }
    }
    await expect(readFile(marker, 'utf8')).rejects.toMatchObject({ code: 'ENOENT' })
    await approval.getByRole('button', { name: approve ? 'Approve once' : 'Reject', exact: true }).click()
    const reply = `Fixture terminal ${cancel ? 'ending turn' : approve ? 'approved' : 'rejected'}`
    await expect.poll(() => events, { timeout: 15_000 }).toEqual([
      'terminal.run', command, String(approve), ...(approve ? ['terminal'] : []), reply,
    ])
    if (!approve) {
      expect(terminals).toHaveLength(0)
      await expect(readFile(marker, 'utf8')).rejects.toMatchObject({ code: 'ENOENT' })
      continue
    }
    await expect.poll(() => terminals.length).toBe(2)
    const [claim, release] = terminals
    expect(claim.terminalId).toBeTruthy()
    expect(claim.execution).toMatchObject({ command, completedAt: null, isBackground: false })
    expect(claim.execution?.executionId).toBeTruthy()
    expect(release.terminalId).toBe(claim.terminalId)
    if (cancel) expect(release.execution).toBeNull()
    else {
      expect(release.execution?.executionId).toBe(claim.execution?.executionId)
      expect(release.execution?.completedAt).toBeTruthy()
      // A completion frame carries output cursors. Verify a fresh subscriber
      // can recover the actual result without counting the echoed command.
      const outputOffset = claim.execution!.outputOffset
      const outputEndOffset = release.execution!.outputEndOffset
      expect(release.execution!.outputOffset).toBe(outputOffset)
      expect(outputEndOffset).toBeGreaterThan(outputOffset)
      const replay = await new Promise<{ data: string, outputOffset: number }>((done, reject) => {
        const socket = new WebSocket(API_URL.replace(/^http/, 'ws') + '/ws?token=' + encodeURIComponent(token))
        const timer = setTimeout(() => { socket.close(); reject(new Error('Terminal replay timed out')) }, 10_000)
        socket.addEventListener('close', () => {
          clearTimeout(timer)
          reject(new Error('Terminal replay socket closed before output'))
        })
        socket.addEventListener('message', event => {
          const { type, payload } = JSON.parse(String(event.data))
          if (type === 'session.created' && payload?.authenticated) {
            socket.send(JSON.stringify({ type: 'terminal.subscribe', terminalId: claim.terminalId, outputOffset, outputEndOffset }))
          }
          if (payload?.type === 'terminal.output' && payload.replay && payload.terminalId === claim.terminalId) {
            done(payload)
            socket.close()
          }
        })
      })
      expect(replay.outputOffset).toBe(outputEndOffset)
      expect(replay.data.split(/\r?\n/)).toContain('approved')
    }
    expect((await readFile(marker, 'utf8')).trim()).toBe(cancel ? 'started' : 'approved')
  }
  // The final write would run after four seconds if ending the turn left the command alive.
  await new Promise(resolve => setTimeout(resolve, 5_000))
  await expect(readFile(resolve(root, 'leaked.txt'), 'utf8')).rejects.toMatchObject({ code: 'ENOENT' })
})
