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
import { mkdir, writeFile } from 'node:fs/promises'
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
